#include "camera_preview.h"

#include <QByteArray>
#include <QImage>
#include <QMutexLocker>
#include <QQuickWindow>
#include <QSGSimpleTextureNode>
#include <QSGTexture>
#include <cstring>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

namespace {
constexpr qint64 kHeaderSize = 4096;
constexpr quint64 kMagic = 0x314d41435855445fULL;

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
        m_uploadedSeq = 0;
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
    update();
    emit frameSeqChanged();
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

quint64 CameraPreview::readFrameLocked() {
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
        if (width == 0 || height == 0 || width > 4096 || height > 4096)
            return 0;
        const quint64 need = static_cast<quint64>(stride) * height;
        if (stride != width * 4 ||
            need + static_cast<quint64>(kHeaderSize) > static_cast<quint64>(m_mappingSize))
            return 0;
        const int iw = static_cast<int>(width);
        const int ih = static_cast<int>(height);
        if (m_frame.width() != iw || m_frame.height() != ih
            || m_frame.format() != QImage::Format_ARGB32) {
            m_frame = QImage(iw, ih, QImage::Format_ARGB32);
        }
        std::memcpy(m_frame.bits(), base + kHeaderSize, static_cast<size_t>(need));
        __atomic_thread_fence(__ATOMIC_ACQUIRE);
        const quint64 seq2 = __atomic_load_n(
            reinterpret_cast<const quint64 *>(base + 8), __ATOMIC_ACQUIRE);
        if (seq1 != seq2)
            continue;
        return seq1;
    }
    return 0;
}

QSGNode *CameraPreview::updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *) {
    auto *node = static_cast<QSGSimpleTextureNode *>(oldNode);
    if (!node) {
        node = new QSGSimpleTextureNode();
        node->setFiltering(QSGTexture::Linear);
        node->setOwnsTexture(true);
    }
    quint64 seq = 0;
    {
        QMutexLocker locker(&m_mutex);
        // Reuse one QImage for the SHM copy and skip redundant uploads when
        // only geometry changed; avoids per-frame heap churn and texture
        // allocations while the preview runs.
        if (node->texture() && m_uploadedSeq != 0 && m_uploadedSeq == m_frameSeq) {
            node->setRect(boundingRect());
            return node;
        }
        seq = readFrameLocked();
        if (seq == 0)
            return node;
        m_uploadedSeq = seq;
    }
    if (window()) {
        QSGTexture *texture =
            window()->createTextureFromImage(m_frame, QQuickWindow::TextureIsOpaque);
        if (texture) {
            node->setTexture(texture);
            node->setOwnsTexture(true);
            node->setRect(boundingRect());
            node->markDirty(QSGNode::DirtyMaterial | QSGNode::DirtyGeometry);
        } else {
            QMutexLocker locker(&m_mutex);
            m_uploadedSeq = 0;
        }
    }
    return node;
}
