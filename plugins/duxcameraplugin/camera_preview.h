#pragma once

#include <QImage>
#include <QMutex>
#include <QQuickItem>
#include <QTimer>
#include <vector>

class CameraPreview : public QQuickItem {
    Q_OBJECT
    Q_PROPERTY(QString shmPath READ shmPath WRITE setShmPath NOTIFY shmPathChanged)
    Q_PROPERTY(quint64 frameSeq READ frameSeq WRITE setFrameSeq NOTIFY frameSeqChanged)
    Q_PROPERTY(bool active READ active WRITE setActive NOTIFY activeChanged)

public:
    explicit CameraPreview(QQuickItem *parent = nullptr);
    ~CameraPreview() override;

    QString shmPath() const { return m_path; }
    void setShmPath(const QString &path);
    quint64 frameSeq() const { return m_frameSeq; }
    void setFrameSeq(quint64 seq);
    bool active() const { return m_active; }
    void setActive(bool active);

signals:
    void shmPathChanged();
    void frameSeqChanged();
    void activeChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *data) override;

private slots:
    void pollFrame();

private:
    bool openMappingLocked();
    void closeMappingLocked();
    quint64 readFrameIntoLocked();

    mutable QMutex m_mutex;
    QString m_path;
    quint64 m_frameSeq = 0;
    bool m_active = false;
    QTimer *m_timer = nullptr;
    unsigned char *m_mapping = nullptr;
    qsizetype m_mappingSize = 0;
    std::vector<unsigned char> m_buffer;
    int m_width = 0;
    int m_height = 0;
    quint64 m_uploadedSeq = 0;
    quint64 m_lastSeenSeq = 0;
};
