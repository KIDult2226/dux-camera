#include <QQmlExtensionPlugin>
#include <qqml.h>
#include "camera_preview.h"

class DuxCameraPlugin : public QQmlExtensionPlugin {
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QQmlExtensionInterface_iid)

public:
    void registerTypes(const char *uri) override {
        qmlRegisterType<CameraPreview>(uri, 1, 0, "CameraPreview");
    }
};

#include "duxcameraplugin.moc"
