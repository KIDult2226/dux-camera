CXX ?= g++
PKG_CONFIG ?= pkg-config
OUT ?= ../../quickshell/Plugins/DuxCamera/libduxcameraplugin.so
QT_CFLAGS := $(shell $(PKG_CONFIG) --cflags Qt6Quick Qt6Qml Qt6Gui Qt6Core)
QT_LIBS := $(shell $(PKG_CONFIG) --libs Qt6Quick Qt6Qml Qt6Gui Qt6Core)
QT_VER := $(shell $(PKG_CONFIG) --modversion Qt6Quick)
QT_INC := $(shell $(PKG_CONFIG) --variable=includedir Qt6Quick)
QT_PRIVATE := -I$(QT_INC)/QtQuick/$(QT_VER) -I$(QT_INC)/QtQuick/$(QT_VER)/QtQuick \
	-I$(QT_INC)/QtQml/$(QT_VER) -I$(QT_INC)/QtQml/$(QT_VER)/QtQml \
	-I$(QT_INC)/QtGui/$(QT_VER) -I$(QT_INC)/QtGui/$(QT_VER)/QtGui \
	-I$(QT_INC)/QtCore/$(QT_VER) -I$(QT_INC)/QtCore/$(QT_VER)/QtCore
QT_HOST_BINS := $(shell $(PKG_CONFIG) --variable=host_bins Qt6Core)
MOC ?= $(firstword $(wildcard /usr/lib/qt6/moc $(QT_HOST_BINS)/moc /usr/lib/qt6/bin/moc $(shell command -v moc-qt6 2>/dev/null) $(shell command -v moc 2>/dev/null)))

all: $(OUT)

$(OUT): camera_preview.cpp camera_preview.h duxcameraplugin.cpp
	@mkdir -p $(dir $(OUT))
	@test -n "$(MOC)" || { echo "moc not found"; exit 1; }
	$(MOC) $(QT_CFLAGS) camera_preview.h -o moc_camera_preview.cpp
	$(MOC) $(QT_CFLAGS) duxcameraplugin.cpp -o duxcameraplugin.moc
	$(CXX) -std=c++17 -O2 -fPIC -shared -I. $(QT_CFLAGS) $(QT_PRIVATE) camera_preview.cpp duxcameraplugin.cpp moc_camera_preview.cpp $(QT_LIBS) -o $(OUT)

clean:
	rm -f $(OUT) moc_camera_preview.cpp duxcameraplugin.moc

.PHONY: all clean
