#include "camera_preview.h"

#include <QByteArray>
#include <QMutexLocker>
#include <QQuickWindow>
#include <QSGSimpleTextureNode>
#include <QSGTexture>
#include <QtQuick/private/qsgplaintexture_p.h>
#include <cstring>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

namespace {
constexpr qint64 kHeaderSize = 4096;
constexpr quint64 kMagic = 0x314d41435855445fULL;
constexpr quint32 kSlots = 3;
constexpr qint64 kSlotBytes = 8 * 1024 * 1024;
constexpr qint64 kOffSlot = 40;

quint64 loadU64(const unsigned char *p) {
    quint64 v = 0;
    std::memcpy(&v, p, sizeof(v));
    return v;
}

quint32 loadU32(const unsigned char *p) {
    quint32 v = 0;
    std::memcpy(&v, p, sizeof(v));
    return v;
}
} // namespace

CameraPreview::CameraPreview(QQuickItem *parent) : QQuickItem(parent) {
    setFlag(ItemHasContents, true);
    m_timer = new QTimer(this);
    m_timer->setTimerType(Qt::PreciseTimer);
    m_timer->setInterval(8);
    connect(m_timer, &QTimer::timeout, this, &CameraPreview::pollFrame);
}

CameraPreview::~CameraPreview() {
    QMutexLocker locker(&m_mutex);
    closeMappingLocked();
}

void CameraPreview::setShmPath(const QString &path) {
    if (m_path == path)
        return;
    {
        QMutexLocker locker(&m_mutex);
        m_path = path;
        m_frameSeq = 0;
        m_uploadedSeq = 0;
        m_lastSeenSeq = 0;
        closeMappingLocked();
    }
    emit shmPathChanged();
    update();
}

void CameraPreview::setFrameSeq(quint64 seq) {
    {
        QMutexLocker locker(&m_mutex);
        if (m_frameSeq == seq)
            return;
        m_frameSeq = seq;
    }
    emit frameSeqChanged();
}

void CameraPreview::setActive(bool active) {
    if (m_active == active)
        return;
    m_active = active;
    if (m_active) {
        m_timer->start();
        update();
    } else {
        m_timer->stop();
    }
    emit activeChanged();
}

bool CameraPreview::openMappingLocked() {
    if (m_mapping)
        return true;
    if (m_path.isEmpty())
        return false;
    const QByteArray file = m_path.toLocal8Bit();
    int fd = ::open(file.constData(), O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return false;
    struct stat st {};
    if (::fstat(fd, &st) < 0 || st.st_size < kHeaderSize + 128) {
        ::close(fd);
        return false;
    }
    void *map = ::mmap(nullptr, static_cast<size_t>(st.st_size), PROT_READ, MAP_SHARED, fd, 0);
    ::close(fd);
    if (map == MAP_FAILED)
        return false;
    m_mapping = static_cast<unsigned char *>(map);
    m_mappingSize = static_cast<qsizetype>(st.st_size);
    return true;
}

void CameraPreview::closeMappingLocked() {
    if (!m_mapping)
        return;
    ::munmap(m_mapping, static_cast<size_t>(m_mappingSize));
    m_mapping = nullptr;
    m_mappingSize = 0;
}

quint64 CameraPreview::readFrameIntoLocked() {
    if (!openMappingLocked())
        return 0;
    const unsigned char *base = m_mapping;
    if (loadU64(base) != kMagic)
        return 0;
    for (int attempt = 0; attempt < 3; ++attempt) {
        const quint64 seq1 = __atomic_load_n(
            reinterpret_cast<const quint64 *>(base + 8), __ATOMIC_ACQUIRE);
        if (seq1 == 0 || (seq1 & 1))
            return 0;
        const quint32 width = loadU32(base + 16);
        const quint32 height = loadU32(base + 20);
        const quint32 stride = loadU32(base + 24);
        const quint32 slot = loadU32(base + kOffSlot);
        if (width == 0 || height == 0 || width > 4096 || height > 4096 || slot >= kSlots)
            return 0;
        const quint64 need = static_cast<quint64>(stride) * height;
        if (stride != width * 4 || need > static_cast<quint64>(kSlotBytes) ||
            kHeaderSize + static_cast<qint64>(slot) * kSlotBytes + static_cast<qint64>(need) >
                static_cast<qint64>(m_mappingSize))
            return 0;
        __atomic_thread_fence(__ATOMIC_ACQUIRE);
        const quint64 seq2 = __atomic_load_n(
            reinterpret_cast<const quint64 *>(base + 8), __ATOMIC_ACQUIRE);
        if (seq1 != seq2)
            continue;
        m_frameSlot = static_cast<int>(slot);
        m_width = static_cast<int>(width);
        m_height = static_cast<int>(height);
        return seq1;
    }
    return 0;
}

void CameraPreview::pollFrame() {
    if (!m_active || !isVisible())
        return;
    bool changed = false;
    {
        QMutexLocker locker(&m_mutex);
        if (!openMappingLocked())
            return;
        const unsigned char *base = m_mapping;
        if (loadU64(base) != kMagic)
            return;
        const quint64 seq = __atomic_load_n(
            reinterpret_cast<const quint64 *>(base + 8), __ATOMIC_ACQUIRE);
        if (seq == 0 || (seq & 1) || seq == m_lastSeenSeq)
            return;
        m_lastSeenSeq = seq;
        changed = true;
    }
    if (changed)
        update();
}

QSGNode *CameraPreview::updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *) {
    auto *node = static_cast<QSGSimpleTextureNode *>(oldNode);
    if (!node) {
        node = new QSGSimpleTextureNode();
        node->setFiltering(QSGTexture::Linear);
        node->setOwnsTexture(true);
    }
    QSGPlainTexture *texture = static_cast<QSGPlainTexture *>(node->texture());
    if (!texture) {
        texture = new QSGPlainTexture();
        texture->setFiltering(QSGTexture::Linear);
        texture->setOwnsTexture(true);
        texture->setHasAlphaChannel(false);
        node->setTexture(texture);
    }
    bool uploaded = false;
    {
        QMutexLocker locker(&m_mutex);
        quint64 currentSeq = 0;
        if (m_mapping && loadU64(m_mapping) == kMagic) {
            currentSeq = __atomic_load_n(
                reinterpret_cast<const quint64 *>(m_mapping + 8), __ATOMIC_ACQUIRE);
        }
        if (!(currentSeq != 0 && !(currentSeq & 1) && currentSeq == m_uploadedSeq)) {
            const quint64 seq = readFrameIntoLocked();
            if (seq != 0 && m_width > 0 && m_height > 0 && m_frameSlot >= 0) {
                // Format_RGB32 is BGRA8 on little endian, which QSGPlainTexture
                // uploads directly into one persistent QRhiTexture. The ring
                // has three slots, so the writer rotates away from the slot
                // being uploaded instead of overwriting it; no QImage memcpy.
                unsigned char *pixels = m_mapping + kHeaderSize
                    + static_cast<qint64>(m_frameSlot) * kSlotBytes;
                QImage image(pixels, m_width, m_height, m_width * 4,
                             QImage::Format_RGB32);
                texture->setImage(image);
                m_uploadedSeq = seq;
                m_frameSeq = seq;
                uploaded = true;
            }
        }
    }
    node->setRect(boundingRect());
    if (uploaded)
        node->markDirty(QSGNode::DirtyMaterial | QSGNode::DirtyGeometry);
    return node;
}
