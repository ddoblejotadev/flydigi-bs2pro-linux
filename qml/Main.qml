import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import FlydigiSpace

Window {
    id: window

    visible: true
    width: 1180
    height: 840
    minimumWidth: 420
    minimumHeight: 360
    title: "Space Station — " + (backend.model.length > 0 ? backend.model : "Flydigi cooler")
    color: Theme.bg

    onClosing: function(close) {
        close.accepted = false
        resident.hideWindow()
    }

    Shortcut {
        sequence: "Escape"
        onActivated: resident.hideWindow()
    }

    // The same actions as the buttons, for when the pointer is busy elsewhere.
    Shortcut {
        sequence: "M"
        onActivated: backend.holdSpeed(Math.max(500, backend.manual ? backend.manualRpm : backend.targetRpm))
    }

    Shortcut {
        sequence: "C"
        onActivated: backend.releaseManual()
    }

    Dialog {
        id: updateDialog
        objectName: "updateDialog"
        anchors.centerIn: parent
        width: Math.min(560, window.width - 40)
        modal: true
        title: "Update available"
        standardButtons: Dialog.NoButton
        visible: false

        ColumnLayout {
            anchors.fill: parent
            spacing: 10

            Text {
                Layout.fillWidth: true
                text: "Space Station v" + backend.latestVersion + " is ready to install."
                color: Theme.text
                font.family: Theme.ui
                font.pixelSize: 15
                font.weight: Font.DemiBold
                wrapMode: Text.WordWrap
            }

            Flickable {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(170, notesText.implicitHeight)
                visible: backend.releaseNotes.length > 0
                clip: true
                contentHeight: notesText.implicitHeight
                boundsBehavior: Flickable.StopAtBounds

                Text {
                    id: notesText
                    width: parent.width
                    text: backend.releaseNotes
                    color: Theme.muted
                    font.family: Theme.ui
                    font.pixelSize: 12
                    wrapMode: Text.WordWrap
                }
            }

            Rectangle {
                Layout.fillWidth: true
                height: 6
                radius: 3
                color: Theme.surfaceHi
                visible: backend.updateState === "downloading" || backend.updateState === "verifying" || backend.updateState === "installing"

                Rectangle {
                    anchors.left: parent.left
                    height: parent.height
                    radius: 3
                    width: parent.width * backend.updateProgress / 100
                    color: Theme.accent
                }
            }

            Text {
                Layout.fillWidth: true
                visible: backend.updateState === "downloading" || backend.updateState === "done" || backend.updateError.length > 0
                text: backend.updateState === "done"
                      ? "Update installed. Restart Space Station to use it."
                      : (backend.updateError.length > 0 ? backend.updateError
                                                        : "Downloading… " + backend.updateProgress + "%")
                color: backend.updateError.length > 0 ? Theme.warn : Theme.muted
                font.family: Theme.ui
                font.pixelSize: 12
                wrapMode: Text.WordWrap
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Pill {
                    objectName: "updateInstallButton"
                    visible: backend.canInstallUpdate && backend.updateState !== "downloading" && backend.updateState !== "done"
                    label: "Update now"
                    tone: Theme.accent
                    filled: true
                    clickable: true
                    onClicked: backend.startUpdateDownload()
                }

                Pill {
                    visible: backend.updateState === "done"
                    label: "Restart now"
                    tone: Theme.accent
                    filled: true
                    clickable: true
                    onClicked: backend.relaunchAfterUpdate()
                }

                Pill {
                    visible: backend.updateState === "downloading"
                    label: "Cancel"
                    tone: Theme.muted
                    clickable: true
                    onClicked: backend.cancelUpdateDownload()
                }

                Pill {
                    label: "Copy installer command"
                    tone: Theme.muted
                    clickable: true
                    onClicked: backend.copyInstallerCommand()
                }

                Pill {
                    label: "Release page"
                    tone: Theme.muted
                    clickable: true
                    onClicked: backend.openReleasePage()
                }

                Item { Layout.fillWidth: true }

                Pill {
                    label: "Ignore this version"
                    tone: Theme.muted
                    clickable: true
                    onClicked: { backend.dismissUpdate(); updateDialog.close(); }
                }

                Pill {
                    label: "Later"
                    tone: Theme.muted
                    clickable: true
                    onClicked: updateDialog.close()
                }
            }
        }
    }

    Shortcut {
        sequence: "0"
        onActivated: backend.setLightMode("off")
    }

    Rectangle {
        anchors.fill: parent

        gradient: Gradient {
            GradientStop { position: 0.0; color: "#0B1222" }
            GradientStop { position: 0.55; color: "#080D16" }
            GradientStop { position: 1.0; color: "#05080D" }
        }

        // A thin accent edge, the only decoration the window needs.
        Rectangle {
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            height: 2
            gradient: Gradient {
                orientation: Gradient.Horizontal
                GradientStop { position: 0.0; color: "transparent" }
                GradientStop { position: 0.5; color: Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.55) }
                GradientStop { position: 1.0; color: "transparent" }
            }
        }

        Flickable {
            id: pageFlickable
            objectName: "pageScroll"
            anchors.fill: parent
            clip: true
            contentWidth: width
            contentHeight: Math.max(pageLayout.implicitHeight + 40, height)
            boundsBehavior: Flickable.StopAtBounds

            ScrollBar.vertical: ScrollBar {
                policy: ScrollBar.AsNeeded
            }

            ColumnLayout {
                id: pageLayout
                x: 20
                y: 20
                width: Math.max(0, pageFlickable.width - 40)
                height: Math.max(implicitHeight, pageFlickable.height - 40)
                spacing: 16

            // Header ---------------------------------------------------------
            RowLayout {
                Layout.fillWidth: true
                spacing: 14

                Rectangle {
                    width: 46
                    height: 46
                    radius: 14
                    color: Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.12)
                    border.width: 1
                    border.color: Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.35)

                    Canvas {
                        anchors.fill: parent
                        onPaint: {
                            const ctx = getContext("2d");
                            ctx.reset();
                            const cx = width / 2;
                            const cy = height / 2;
                            ctx.strokeStyle = "#22D3EE";
                            ctx.lineWidth = 2.4;
                            ctx.lineCap = "round";

                            for (let blade = 0; blade < 3; blade++) {
                                const angle = blade * Math.PI * 2 / 3 - Math.PI / 2;
                                ctx.beginPath();
                                ctx.arc(cx + Math.cos(angle) * 5.5, cy + Math.sin(angle) * 5.5, 6, angle - 0.7, angle + 0.9);
                                ctx.stroke();
                            }

                            ctx.beginPath();
                            ctx.arc(cx, cy, 2.4, 0, Math.PI * 2);
                            ctx.fillStyle = "#22D3EE";
                            ctx.fill();
                        }
                    }
                }

                ColumnLayout {
                    spacing: 1

                    Text {
                        text: "SPACE STATION"
                        color: Theme.muted
                        font.family: Theme.ui
                        font.pixelSize: 12
                        font.letterSpacing: 3
                    }

                    Text {
                        text: backend.model.length > 0 ? backend.model : "Flydigi cooler"
                        color: Theme.text
                        font.family: Theme.ui
                        font.pixelSize: 26
                        font.weight: Font.DemiBold
                    }
                }

                Item { Layout.fillWidth: true }

                Button {
                    objectName: "quitApplication"
                    text: "Quit"
                    Accessible.description: "Quit the GUI; the cooler daemon keeps running"
                    onClicked: resident.quit()
                }

                Pill {
                    label: backend.connected ? "LIVE" : "NO DAEMON"
                    tone: backend.connected ? Theme.good : Theme.bad
                    filled: true
                }

                Pill {
                    visible: window.width >= 760 && backend.transport.length > 0
                    label: backend.transport === "bluetooth" ? "BLUETOOTH" : "CABLE"
                    tone: Theme.muted
                }

                Pill {
                    visible: window.width >= 760 && backend.supply.length > 0
                    label: backend.supply === "full"
                           ? "SUPPLY FULL"
                           : backend.supply === "medium"
                             ? "SUPPLY MEDIUM · " + backend.supplyMaxRpm
                             : "SUPPLY LOW · " + backend.supplyMaxRpm
                    tone: backend.supply === "full" ? Theme.good : Theme.warn
                    filled: true
                }
            }

            // Body -----------------------------------------------------------
            GridLayout {
                id: bodyLayout
                objectName: "bodyLayout"
                Layout.fillWidth: true
                Layout.fillHeight: true
                columns: window.width >= 1500 ? 3 : (window.width >= 980 ? 2 : 1)
                columnSpacing: 18
                rowSpacing: 18

                ColumnLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: bodyLayout.columns >= 2
                    Layout.preferredWidth: bodyLayout.columns === 3 ? Math.min(660, window.width * 0.38) : -1
                    spacing: 18

                Rectangle {
                    Layout.fillWidth: true
                    // The card fills the cell beside the controls; the dial
                    // caps itself inside (Gauge.dialSize) instead of the
                    // cell showing empty page background below it.
                    Layout.fillHeight: bodyLayout.columns >= 2
                    Layout.preferredHeight: bodyLayout.columns >= 2 ? -1 : Math.max(280, Math.min(420, window.width * 0.6))
                    Layout.minimumHeight: 260
                    radius: Theme.radius
                    color: Theme.surface
                    border.width: 1
                    border.color: Theme.line

                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 16
                        spacing: 6

                        RowLayout {
                            Layout.fillWidth: true

                            Text {
                                text: "COOLING"
                                color: Theme.muted
                                font.family: Theme.ui
                                font.pixelSize: 13
                                font.weight: Font.DemiBold
                                font.letterSpacing: 2
                            }

                            Item { Layout.fillWidth: true }

                            Pill {
                                label: Math.round(100 * Math.min(1, backend.currentRpm / 4000)) + "%"
                                tone: Theme.muted
                            }
                        }

                        Gauge {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            value: backend.currentRpm
                            target: backend.targetRpm
                            ceiling: 4000
                            limit: backend.supplyMaxRpm
                            manual: backend.manual
                            leading: backend.leading
                            modeLabel: !backend.connected ? "OFFLINE"
                                : backend.manual ? "MANUAL"
                                : backend.smartMode ? "AUTO"
                                : backend.fixedGear ? "GEAR"
                                : "UNKNOWN"
                            modeColor: !backend.connected ? Theme.bad
                                : backend.manual ? Theme.warn
                                : backend.smartMode ? Theme.accent
                                : backend.fixedGear ? Theme.good
                                : Theme.muted
                        }
                    }
                }

                    TempList {
                        Layout.fillWidth: true
                    }
                }

                ColumnLayout {
                    id: sideColumn
                    Layout.fillWidth: true
                    Layout.fillHeight: bodyLayout.columns >= 2
                    Layout.columnSpan: bodyLayout.columns === 3 ? 2 : 1
                    Layout.preferredWidth: bodyLayout.columns === 3 ? window.width * 0.58 : (bodyLayout.columns === 2 ? Math.min(560, Math.max(430, window.width * 0.30)) : -1)
                    Layout.maximumWidth: bodyLayout.columns === 2 ? Math.min(560, Math.max(430, window.width * 0.30)) : -1
                    spacing: 18

                    Controls {
                        objectName: "coolingControls"
                        splitLayout: bodyLayout.columns === 3
                        compact: window.height < 950
                        Layout.fillWidth: true
                        Layout.fillHeight: bodyLayout.columns >= 2
                    }
                }
            }

            // Footer ---------------------------------------------------------
            RowLayout {
                objectName: "curvesFooter"
                Layout.fillWidth: true
                spacing: 10

                Text {
                    text: "CURVES"
                    color: Theme.muted
                    font.family: Theme.ui
                    font.pixelSize: 12
                    font.weight: Font.DemiBold
                    font.letterSpacing: 2
                }

                Repeater {
                    model: backend.demands

                    delegate: Pill {
                        required property var modelData
                        label: modelData.name.toUpperCase() + "  " + modelData.temp + "°  →  " + modelData.rpm + " RPM"
                        tone: modelData.panic ? Theme.bad : Theme.muted
                        filled: modelData.panic
                    }
                }

                Item { Layout.fillWidth: true }

                Text {
                    objectName: "deviceHelpHint"
                    visible: !backend.connected
                    text: "Cooler not detected — check the USB/BT connection. If it stays missing, install the device permission rule (see README)."
                    color: Theme.warn
                    font.family: Theme.ui
                    font.pixelSize: 12
                    wrapMode: Text.WordWrap
                    Layout.maximumWidth: 420
                }

                Pill {
                    objectName: "updateAvailablePill"
                    visible: backend.updateAvailable
                    label: "Update v" + backend.latestVersion + " available"
                    tone: Theme.accent
                    filled: true
                    clickable: true
                    onClicked: updateDialog.open()
                }

                Pill {
                    visible: backend.problem.length > 0
                    label: backend.problem
                    tone: Theme.bad
                    filled: true
                }

                Pill {
                    visible: !backend.configWritable
                    label: "CONFIG READ-ONLY"
                    tone: Theme.warn
                }

                Text {
                    text: backend.socketPath
                    color: Theme.muted
                    font.family: Theme.mono
                    font.pixelSize: 12
                    opacity: 0.6
                }
            }
        }
        }
    }
}
