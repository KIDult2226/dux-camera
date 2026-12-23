#pragma once

#include <QImage>
#include <QMutex>
#include <QQuickItem>

class CameraPreview : public QQuickItem {
    Q_OBJECT
    Q_PROPERTY(QString shmPath READ shmPath WRITE setShmPath NOTIFY shmPathChanged)
    Q_PROPERTY(quint64 frameSeq READ frameSeq WRITE setFrameSeq NOTIFY frameSeqChanged)

public:
    explicit CameraPreview(QQuickItem *parent = nullptr);
    ~CameraPreview() override;

    QString shmPath() const { return m_path; }
    void setShmPath(const QString &path);
    quint64 frameSeq() const { return m_frameSeq; }
    void setFrameSeq(quint64 seq);

signals:
    void shmPathChanged();
    void frameSeqChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *data) override;

private:
    bool openMappingLocked();
    void closeMappingLocked();
    quint64 readFrameLocked();

    mutable QMutex m_mutex;
    QString m_path;
    quint64 m_frameSeq = 0;
    unsigned char *m_mapping = nullptr;
    qsizetype m_mappingSize = 0;
    QImage m_frame;
    quint64 m_uploadedSeq = 0;
};
