#include "camera_preview.h"

#include <QByteArray>
#include <QImage>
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
    closeMapping();
}

void CameraPreview::setShmPath(const QString &path) {
    if (m_path == path)
        return;
    m_path = path;
    closeMapping();
    emit shmPathChanged();
    update();
}

void CameraPreview::setFrameSeq(quint64 seq) {
    if (m_frameSeq == seq)
        return;
    m_frameSeq = seq;
    update();
    emit frameSeqChanged();
}

bool CameraPreview::openMapping() {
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

void CameraPreview::closeMapping() {
    if (!m_mapping)
        return;
    ::munmap(m_mapping, static_cast<size_t>(m_mappingSize));
    m_mapping = nullptr;
    m_mappingSize = 0;
}

bool CameraPreview::readFrame(QImage &image) {
    if (!openMapping())
        return false;
    const unsigned char *base = m_mapping;
    if (loadU64(base) != kMagic)
        return false;
    for (int attempt = 0; attempt < 3; ++attempt) {
        const quint64 seq1 = __atomic_load_n(
            reinterpret_cast<const quint64 *>(base + 8), __ATOMIC_ACQUIRE);
        if (seq1 == 0 || (seq1 & 1))
            return false;
        const quint32 width = loadU32(base + 16);
        const quint32 height = loadU32(base + 20);
        const quint32 stride = loadU32(base + 24);
        if (width == 0 || height == 0 || width > 4096 || height > 4096)
            return false;
        const quint64 need = static_cast<quint64>(stride) * height;
        if (stride != width * 4 ||
            need + static_cast<quint64>(kHeaderSize) > static_cast<quint64>(m_mappingSize))
            return false;
        QImage next(static_cast<int>(width), static_cast<int>(height),
                    QImage::Format_ARGB32);
        const unsigned char *pixels = base + kHeaderSize;
        for (quint32 row = 0; row < height; ++row)
            std::memcpy(next.scanLine(static_cast<int>(row)),
                        pixels + static_cast<quint64>(row) * stride, stride);
        __atomic_thread_fence(__ATOMIC_ACQUIRE);
        const quint64 seq2 = __atomic_load_n(
            reinterpret_cast<const quint64 *>(base + 8), __ATOMIC_ACQUIRE);
        if (seq1 != seq2)
            continue;
        image = std::move(next);
        return true;
    }
    return false;
}

QSGNode *CameraPreview::updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *) {
    auto *node = static_cast<QSGSimpleTextureNode *>(oldNode);
    if (!node) {
        node = new QSGSimpleTextureNode();
        node->setFiltering(QSGTexture::Linear);
        node->setOwnsTexture(true);
    }
    QImage image;
    if (readFrame(image) && window()) {
        QSGTexture *texture = window()->createTextureFromImage(image);
        if (texture) {
            node->setTexture(texture);
            node->setOwnsTexture(true);
            node->setRect(boundingRect());
            node->markDirty(QSGNode::DirtyMaterial | QSGNode::DirtyGeometry);
        }
    }
    return node;
}
