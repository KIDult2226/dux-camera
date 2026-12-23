pragma Singleton
import QtQuick

QtObject {
    property bool beautyEnabled: true
    property int beautySmooth: 45
    property int beautyWhiten: 30
    property int beautyRosy: 25
    property string beautyFilter: "natural"
    property int stockFilter: -1
    property bool stockBokeh: true
    property bool recordAudio: true
    property string videoCodec: "h264"
    property bool mirrorFront: true
}
