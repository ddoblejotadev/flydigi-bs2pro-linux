import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import FlydigiSpace

/// Everything that changes what the cooler does: the speed, the stored gears,
/// what it does on its own and whether the strip is lit.
Rectangle {
    id: card

    color: card.splitLayout ? "transparent" : Theme.surface
    radius: Theme.radius
    border.width: card.splitLayout ? 0 : 1
    border.color: Theme.line

    implicitHeight: content.implicitHeight + 44

    // Symbolic daemon effect name; the preset cards below set this.
    property string selectedRgbEffect: "Rainbow"
    property bool presetApplied: false
    // Wide windows split the card into Speed/Gears and Lighting columns.
    property bool splitLayout: false
    // Short windows use tighter paddings and slightly smaller text.
    property bool compact: false


    Dialog {
        id: presetEditor
        objectName: "presetEditorDialog"
        parent: Overlay.overlay
        x: Math.round((parent.width - width) / 2)
        y: Math.round((parent.height - height) / 2)
        width: Math.min(440, parent ? parent.width - 24 : 440)
        modal: true
        dim: true
        title: "Edit preset"
        property string effect: ""
        property var draftColors: []
        property var previewColors: []
        property int previewSlot: 0
        property int loopLength: 1
        property int selectedChip: 0
        property int draftSpeed: 95

        function loopLengthFor(effectName, colors) {
            switch (effectName) {
            case "Breathing":
                return Math.min(9, colors.length * 2 - 1) + 1;
            case "Wave":
            case "Streaming":
            case "Rotation":
                return 6;
            case "Rainbow":
                return 7;
            case "Flash":
                return 2;
            default:
                return 1;
            }
        }

        function refreshPreview() {
            loopLength = loopLengthFor(effect, draftColors);
            if (loopLength > 0)
                previewSlot = previewSlot % loopLength;
            previewColors = backend.presetPreviewFrame(effect, draftColors, previewSlot);
        }

        function openFor(name) {
            effect = name;
            draftColors = backend.presetColorList(name);
            draftSpeed = backend.presetSpeedFor(name);
            presetNameField.text = backend.presetCustomName(name);
            selectedChip = 0;
            previewSlot = 0;
            refreshPreview();
            syncPickerFromChip();
            open();
        }

        function hsvToHex(h, s, v) {
            h = ((h % 360) + 360) % 360;
            s /= 100;
            v /= 100;
            var c = v * s;
            var x = c * (1 - Math.abs((h / 60) % 2 - 1));
            var m = v - c;
            var r = 0, g = 0, b = 0;
            if (h < 60) { r = c; g = x; }
            else if (h < 120) { r = x; g = c; }
            else if (h < 180) { g = c; b = x; }
            else if (h < 240) { g = x; b = c; }
            else if (h < 300) { r = x; b = c; }
            else { r = c; b = x; }
            function ch(t) {
                return Math.round((t + m) * 255).toString(16).padStart(2, "0").toUpperCase();
            }
            return "#" + ch(r) + ch(g) + ch(b);
        }

        function syncPickerFromChip() {
            var hex = draftColors[selectedChip] || "#FFFFFF";
            var col = Qt.color(hex);
            var mx = Math.max(col.r, col.g, col.b);
            var mn = Math.min(col.r, col.g, col.b);
            var d = mx - mn;
            var h = 0;
            if (d > 0) {
                if (mx === col.r) h = ((col.g - col.b) / d) % 6;
                else if (mx === col.g) h = (col.b - col.r) / d + 2;
                else h = (col.r - col.g) / d + 4;
                h *= 60;
                if (h < 0) h += 360;
            }
            hueSlider.value = h;
            satSlider.value = mx > 0 ? d / mx * 100 : 0;
            valSlider.value = mx * 100;
        }

        function applyPicker() {
            if (selectedChip < 0 || selectedChip >= draftColors.length)
                return;
            var updated = draftColors.slice();
            updated[selectedChip] = hsvToHex(hueSlider.value, satSlider.value, valSlider.value);
            draftColors = updated;
            refreshPreview();
        }

        Timer {
            objectName: "presetPreviewTimer"
            // Frame duration tracks the firmware LoopTime for this speed
            // percent (LoopTime = 101 - pct), ~80 ms per LoopTime unit, so
            // the preview paces like the device instead of racing ahead.
            interval: Math.max(40, Math.min(2000, (101 - presetEditor.draftSpeed) * 80))
            running: presetEditor.visible
            repeat: true
            onTriggered: {
                presetEditor.previewSlot = (presetEditor.previewSlot + 1) % presetEditor.loopLength;
                presetEditor.refreshPreview();
            }
        }

        contentItem: ColumnLayout {
            spacing: 10

            Rectangle {
                Layout.fillWidth: true
                height: 64
                radius: 12
                color: Theme.bg
                border.width: 1
                border.color: Theme.line

                RowLayout {
                    anchors.centerIn: parent
                    spacing: 10

                    Repeater {
                        model: 6

                        delegate: Rectangle {
                            required property int index

                            width: 26
                            height: 26
                            radius: 13
                            color: presetEditor.previewColors[index] !== undefined
                                   ? presetEditor.previewColors[index] : "#000000"
                            border.width: 1
                            border.color: Qt.rgba(0, 0, 0, 0.35)

                            Behavior on color {
                                ColorAnimation { duration: 120 }
                            }
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Text {
                    text: "Speed"
                    color: Theme.muted
                    font.family: Theme.ui
                    font.pixelSize: card.compact ? 11 : 12
                }

                Slider {
                    objectName: "presetEditorSpeed"
                    Layout.fillWidth: true
                    from: 1
                    to: 100
                    value: presetEditor.draftSpeed
                    onMoved: presetEditor.draftSpeed = Math.round(value)
                }

                Text {
                    text: Math.round(presetEditor.draftSpeed) + "%"
                    color: Theme.muted
                    font.family: Theme.ui
                    font.pixelSize: card.compact ? 11 : 12
                }
            }

            Text {
                text: "Color sequence"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 11 : 12
                font.weight: Font.DemiBold
            }

            Flow {
                Layout.fillWidth: true
                spacing: 6

                Repeater {
                    model: presetEditor.draftColors

                    delegate: Rectangle {
                        required property var modelData
                        required property int index

                        objectName: "presetChip_" + index
                        width: 30
                        height: 30
                        radius: 15
                        color: modelData
                        border.width: presetEditor.selectedChip === index ? 2 : 1
                        border.color: presetEditor.selectedChip === index ? Theme.accent : Theme.line

                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: {
                                presetEditor.selectedChip = parent.index;
                                presetEditor.syncPickerFromChip();
                            }
                        }
                    }
                }

                Rectangle {
                    objectName: "presetEditorAdd"
                    width: 30
                    height: 30
                    radius: 15
                    color: "transparent"
                    border.width: 1
                    border.color: Theme.line
                    visible: presetEditor.draftColors.length < 6

                    Text {
                        anchors.centerIn: parent
                        text: "+"
                        color: Theme.muted
                        font.family: Theme.ui
                        font.pixelSize: 16
                    }

                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: {
                            if (presetEditor.draftColors.length < 6) {
                                presetEditor.draftColors = presetEditor.draftColors.concat(["#FFFFFF"]);
                                presetEditor.selectedChip = presetEditor.draftColors.length - 1;
                                presetEditor.refreshPreview();
                            }
                        }
                    }
                }
            }

            Rectangle {
                objectName: "presetPicker"
                Layout.fillWidth: true
                radius: 12
                color: Theme.surfaceHi
                border.width: 1
                border.color: Theme.line
                implicitHeight: pickerColumn.implicitHeight + 16

                ColumnLayout {
                    id: pickerColumn
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 2

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        Text {
                            text: "Color"
                            color: Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                        }

                        Text {
                            text: presetEditor.draftColors[presetEditor.selectedChip] || ""
                            color: Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        Text {
                            text: "Hue"
                            color: Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                        }

                        Slider {
                            id: hueSlider
                            objectName: "presetPickerHue"
                            Layout.fillWidth: true
                            from: 0
                            to: 360
                            value: 0
                            onMoved: {
                                // A white/black chip has no chroma for Hue
                                // to act on; raise it so the drag lands.
                                if (satSlider.value <= 0)
                                    satSlider.value = 100;
                                if (valSlider.value <= 0)
                                    valSlider.value = 100;
                                presetEditor.applyPicker();
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        Text {
                            text: "Saturation"
                            color: Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                        }

                        Slider {
                            id: satSlider
                            objectName: "presetPickerSaturation"
                            Layout.fillWidth: true
                            from: 0
                            to: 100
                            value: 100
                            onMoved: {
                                if (valSlider.value <= 0)
                                    valSlider.value = 100;
                                presetEditor.applyPicker();
                            }
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8

                        Text {
                            text: "Brightness"
                            color: Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                        }

                        Slider {
                            id: valSlider
                            objectName: "presetPickerValue"
                            Layout.fillWidth: true
                            from: 0
                            to: 100
                            value: 100
                            onMoved: presetEditor.applyPicker()
                        }
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 6

                        Repeater {
                            model: [
                                { name: "White", value: "#FFFFFF" },
                                { name: "Red", value: "#FF0000" },
                                { name: "Orange", value: "#FF7F00" },
                                { name: "Yellow", value: "#FFFF00" },
                                { name: "Green", value: "#00FF00" },
                                { name: "Blue", value: "#0074FF" },
                                { name: "Violet", value: "#8B5CF6" },
                                { name: "Black", value: "#000000" }
                            ]

                            delegate: Rectangle {
                                required property var modelData

                                objectName: "presetSwatch_" + modelData.name.toLowerCase()
                                width: 24
                                height: 24
                                radius: 12
                                color: modelData.value
                                border.width: 1
                                border.color: Theme.line

                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: {
                                        if (presetEditor.selectedChip >= 0
                                            && presetEditor.selectedChip < presetEditor.draftColors.length) {
                                            var updated = presetEditor.draftColors.slice();
                                            updated[presetEditor.selectedChip] = parent.modelData.value;
                                            presetEditor.draftColors = updated;
                                            presetEditor.syncPickerFromChip();
                                            presetEditor.refreshPreview();
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Button {
                    objectName: "presetEditorRemove"
                    text: "Remove"
                    enabled: presetEditor.draftColors.length > 1
                    onClicked: {
                        var reduced = presetEditor.draftColors.slice();
                        reduced.splice(presetEditor.selectedChip, 1);
                        presetEditor.draftColors = reduced;
                        if (presetEditor.selectedChip >= reduced.length)
                            presetEditor.selectedChip = reduced.length - 1;
                        presetEditor.refreshPreview();
                    }
                }

                Button {
                    objectName: "presetEditorLeft"
                    text: "◀"
                    enabled: presetEditor.selectedChip > 0
                    onClicked: {
                        var swapped = presetEditor.draftColors.slice();
                        var tmp = swapped[presetEditor.selectedChip - 1];
                        swapped[presetEditor.selectedChip - 1] = swapped[presetEditor.selectedChip];
                        swapped[presetEditor.selectedChip] = tmp;
                        presetEditor.draftColors = swapped;
                        presetEditor.selectedChip -= 1;
                        presetEditor.refreshPreview();
                    }
                }

                Button {
                    objectName: "presetEditorRight"
                    text: "▶"
                    enabled: presetEditor.selectedChip < presetEditor.draftColors.length - 1
                    onClicked: {
                        var swapped = presetEditor.draftColors.slice();
                        var tmp = swapped[presetEditor.selectedChip + 1];
                        swapped[presetEditor.selectedChip + 1] = swapped[presetEditor.selectedChip];
                        swapped[presetEditor.selectedChip] = tmp;
                        presetEditor.draftColors = swapped;
                        presetEditor.selectedChip += 1;
                        presetEditor.refreshPreview();
                    }
                }

                Item { Layout.fillWidth: true }

                Text {
                    text: backend.hasPresetColorOverride(presetEditor.effect) ? "custom" : "default"
                    color: Theme.muted
                    font.family: Theme.ui
                    font.pixelSize: card.compact ? 11 : 12
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Text {
                    text: "Name"
                    color: Theme.muted
                    font.family: Theme.ui
                    font.pixelSize: card.compact ? 11 : 12
                }

                TextField {
                    id: presetNameField
                    objectName: "presetEditorName"
                    Layout.fillWidth: true
                    placeholderText: presetEditor.effect
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 8

                Button {
                    objectName: "presetEditorReset"
                    text: "Reset default"
                    onClicked: {
                        backend.resetPresetColors(presetEditor.effect);
                        presetEditor.draftColors = backend.presetColorList(presetEditor.effect);
                        presetEditor.selectedChip = 0;
                        presetEditor.refreshPreview();
                    }
                }

                Item { Layout.fillWidth: true }

                Button {
                    text: "Close"
                    onClicked: presetEditor.close()
                }

                Button {
                    objectName: "presetEditorApply"
                    text: "Apply"
                    highlighted: true
                    onClicked: {
                        backend.setPresetColors(presetEditor.effect, presetEditor.draftColors, presetNameField.text.trim(), Math.round(presetEditor.draftSpeed));
                        if (backend.sendExperimentalRgbEffect(presetEditor.effect)) {
                            card.selectedRgbEffect = presetEditor.effect;
                            card.presetApplied = true;
                        }
                        presetEditor.close();
                    }
                }
            }
        }
    }

    // The editor seeds from the locally saved curve when one exists. Daemon
    // readback still has no verified Custom index, so points are never inferred
    // from firmware state.
    Dialog {
        id: curveEditor
        objectName: "customCurveEditor"
        parent: Overlay.overlay
        x: Math.round((parent.width - width) / 2)
        y: Math.round((parent.height - height) / 2)
        width: Math.min(380, parent ? parent.width - 24 : 380)
        modal: true
        dim: true
        title: "Custom cooling curve"
        property string feedback: ""
        onOpened: {
            const saved = backend.savedCustomCurve;
            for (let i = 0; i < pointRows.count; ++i) {
                pointRows.itemAt(i).temperatureText = String(saved.length === 8 ? saved[i].temp_c : 30 + i * 10);
                pointRows.itemAt(i).rpmText = saved.length === 8 ? String(saved[i].rpm) : "";
            }
            feedback = "";
        }
        readonly property int rpmCap: Math.min(4000, backend.supplyMaxRpm)
        readonly property var points: {
            const result = [];
            let previous = 29;
            for (let i = 0; i < pointRows.count; ++i) {
                const row = pointRows.itemAt(i);
                if (!row || !row.temperatureValid || !row.rpmValid)
                    return [];
                const temperature = Number(row.temperatureText);
                const rpm = Number(row.rpmText);
                if (!isFinite(temperature) || !isFinite(rpm)
                    || temperature <= previous || rpm > rpmCap)
                    return [];
                result.push({temp_c: temperature, rpm: rpm});
                previous = temperature;
            }
            return result;
        }

        contentItem: ColumnLayout {
            spacing: 6
            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: "Saved on this computer. Enter 8 points: 30–100 °C in increasing order, "
                    + "500–" + curveEditor.rpmCap + " RPM. RPM may decrease."
            }
            Repeater {
                id: pointRows
                model: 8
                delegate: RowLayout {
                    required property int index
                    property alias temperatureText: temperature.text
                    property alias rpmText: rpm.text
                    readonly property alias temperatureValid: temperature.acceptableInput
                    readonly property alias rpmValid: rpm.acceptableInput
                    Label { text: (index + 1) + "."; Layout.preferredWidth: 18 }
                    TextField {
                        id: temperature
                        objectName: "curveTemperature_" + index
                        Layout.fillWidth: true
                        Layout.preferredWidth: 90
                        implicitHeight: 30
                        text: String(30 + index * 10)
                        validator: IntValidator { bottom: 30; top: 100 }
                        Accessible.name: "Point " + (index + 1) + " temperature in Celsius"
                        onTextChanged: curveEditor.feedback = ""
                    }
                    Label { text: "°C" }
                    TextField {
                        id: rpm
                        objectName: "curveRpm_" + index
                        Layout.fillWidth: true
                        Layout.preferredWidth: 90
                        implicitHeight: 30
                        placeholderText: "RPM"
                        validator: IntValidator { bottom: 500; top: curveEditor.rpmCap }
                        Accessible.name: "Point " + (index + 1) + " RPM"
                        onTextChanged: curveEditor.feedback = ""
                    }
                    Label { text: "RPM" }
                }
            }
            Label {
                objectName: "customCurveFeedback"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: curveEditor.feedback
                visible: text.length > 0
            }
            Label {
                objectName: "customCurveProblem"
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: backend.problem
                color: Theme.warn
                visible: text.length > 0
            }
            RowLayout {
                Layout.fillWidth: true
                Button { text: "Close"; onClicked: curveEditor.close() }
                Item { Layout.fillWidth: true }
                Button {
                    objectName: "customCurveSave"
                    text: "Save locally"
                    enabled: curveEditor.points.length === 8
                    onClicked: curveEditor.feedback = backend.saveCustomCurve(curveEditor.points)
                        ? "Saved locally; cooling is unchanged."
                        : "Could not save locally. Previous curve is unchanged."
                }
                Button {
                    objectName: "customCurveApply"
                    text: "Submit custom"
                    enabled: backend.connected && curveEditor.points.length === 8
                    onClicked: {
                        if (backend.setCustomCurve(curveEditor.points)) {
                            backend.setAutomatic();
                            curveEditor.feedback = "Submitted; awaiting daemon confirmation.";
                        } else {
                            curveEditor.feedback = "Not submitted. Check connection and point limits.";
                        }
                    }
                }
            }
        }
    }

    GridLayout {
        id: content
        anchors.fill: parent
        anchors.margins: card.compact ? 12 : 18
        columns: card.splitLayout ? 2 : 1
        columnSpacing: card.compact ? 12 : 18
        rowSpacing: card.compact ? 8 : 12

        Rectangle {
            objectName: "presetPartSpeed"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            Layout.fillHeight: card.splitLayout
            color: card.splitLayout ? Theme.surface : "transparent"
            radius: Theme.radius
            border.width: card.splitLayout ? 1 : 0
            border.color: Theme.line
            implicitHeight: partA.implicitHeight + (card.splitLayout ? 24 : 0)

        ColumnLayout {
            id: partA
            anchors.fill: parent
            anchors.margins: card.splitLayout ? 12 : 0
            spacing: card.compact ? 8 : 12

        // Speed -------------------------------------------------------------
        RowLayout {
            Layout.fillWidth: true
            Text {
                text: "SPEED"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 12 : 13
                font.weight: Font.DemiBold
                font.letterSpacing: 2
            }
            Item { Layout.fillWidth: true }

            RowLayout {
                spacing: 6

                Repeater {
                    model: [
                        { label: "AUTO", isManual: false },
                        { label: "MANUAL", isManual: true }
                    ]

                    delegate: Rectangle {
                        required property var modelData
                        required property int index
                        objectName: modelData.isManual ? "manualMode" : "automaticMode"

                        readonly property bool selected: modelData.isManual
                            ? (!backend.smartMode && (backend.manual || backend.fixedGear)) : backend.smartMode

                        width: 78
                        height: 28
                        radius: 9
                        color: selected ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.16) : "transparent"
                        border.width: 1
                        border.color: selected ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.5) : Theme.line

                        Text {
                            anchors.centerIn: parent
                            text: parent.modelData.label
                            color: parent.selected ? Theme.accent : Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                            font.weight: Font.DemiBold
                            font.letterSpacing: 1
                        }

                        MouseArea {
                            objectName: parent.modelData.isManual ? "manualMouseArea" : "automaticMouseArea"
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: {
                                if (parent.modelData.isManual)
                                    backend.writeGear("standard", Math.min(2400, backend.supplyMaxRpm));
                                else
                                    backend.setAutomatic();
                            }
                        }
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Text {
                objectName: "coolingStatus"
                text: backend.manual ? "Linux manual override: " + backend.manualRpm + " rpm"
                    : backend.smartMode ? "Smart Speed active"
                    : backend.fixedGear ? "fixed gear: " + backend.targetRpm + " rpm"
                    : "cooling mode not reported as active"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 12 : 13
            }
            Item { Layout.fillWidth: true }
            Text {
                visible: backend.supplyMaxRpm < 4000
                text: "supply caps at " + backend.supplyMaxRpm
                color: Theme.warn
                font.family: Theme.ui
                font.pixelSize: card.compact ? 12 : 13
            }
        }

        Text {
            objectName: "autoTelemetry"
            Layout.fillWidth: true
            text: {
                var cpu = backend.temps.find(function (row) { return row.name === "CPU"; });
                var temp = cpu ? cpu.value + "°C CPU Package" : "temperature sensor unavailable";
                var curve = backend.curvePreset ? backend.curvePreset : "community provisional";
                return temp + " · curve: " + curve + " · target: " + backend.targetRpm + " rpm · actual: " + backend.currentRpm + " rpm";
            }
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
            wrapMode: Text.WordWrap
        }

        Rectangle {
            Layout.fillWidth: true
            height: 1
            color: Theme.line
        }

        Text {
            text: "SMART SPEED / AUTO"
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
            font.weight: Font.DemiBold
            font.letterSpacing: 1.2
        }

        Text {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: "AUTO adjusts fan speed from temperature. Quiet favors lower noise; "
                + "Performance raises RPM sooner; Custom lets you edit the curve."
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 6
            Repeater {
                model: ["Quiet", "Performance", "Custom"]
                delegate: Button {
                    required property string modelData
                    required property int index
                    objectName: "curvePreset_" + modelData.toLowerCase()
                    Layout.fillWidth: true
                    implicitHeight: 28
                    text: modelData
                    font.pixelSize: card.compact ? 12 : 13
                    highlighted: backend.curvePreset === modelData.toLowerCase()
                    enabled: backend.connected
                    onClicked: {
                        if (index !== 2) {
                            backend.setCurvePreset(index);
                        } else if (backend.savedCustomCurve.length !== 8) {
                            curveEditor.open();
                        } else if (backend.setCustomCurve(backend.savedCustomCurve)) {
                            backend.setAutomatic();
                        } else {
                            curveEditor.open();
                            curveEditor.feedback = "Saved curve cannot be applied with the current supply limit. Edit the points first.";
                        }
                    }
                }
            }
            Button {
                objectName: "editCustomCurve"
                text: "Edit…"
                implicitHeight: 28
                enabled: backend.connected
                Accessible.name: "Edit custom cooling curve"
                onClicked: curveEditor.open()
            }
        }

        Text {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: backend.manual ? "Manual gear is active; AUTO presets are paused until you select AUTO." :
                "AUTO is active. Manual gears hold a fixed stored RPM until released."
            color: backend.manual ? Theme.warn : Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
        }

        // Gears -------------------------------------------------------------
        Text {
            text: "MANUAL SPEED"
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
            font.weight: Font.DemiBold
            font.letterSpacing: 1.2
        }

        Text {
            text: "Choose one of four gears and one of its three stored levels"
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
        }

        Text {
            text: "STORED GEARS"
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 12 : 13
            font.weight: Font.DemiBold
            font.letterSpacing: 2
        }

        GridLayout {
            Layout.fillWidth: true
            columns: 2
            columnSpacing: 10
            rowSpacing: 10

            Repeater {
                model: backend.gears

                delegate: Rectangle {
                    id: gearCard
                    objectName: "gear_" + modelData.name

                    required property var modelData
                    readonly property var levels: {
                        const values = {
                            quiet: [1300, 1700, 1900],
                            standard: [2100, 2400, 2700],
                            strong: [2800, 3000, 3300],
                            overclock: [3500, 3700, 4000]
                        };
                        return values[modelData.name] || [modelData.rpm];
                    }
                    readonly property bool active: backend.fixedGear
                        && !backend.manual && !backend.smartMode
                        && levels.indexOf(backend.targetRpm) >= 0

                    Layout.fillWidth: true
                    implicitHeight: card.compact ? 78 : 92
                    radius: 12
                    color: active ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.14) : Theme.surfaceHi
                    border.width: 1
                    border.color: active ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.45) : Theme.line
                    opacity: modelData.allowed ? 1.0 : 0.45

                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 12
                        spacing: 6

                        RowLayout {
                            Layout.fillWidth: true
                            Text {
                                text: gearCard.modelData.name
                                color: Theme.text
                                font.family: Theme.ui
                                font.pixelSize: card.compact ? 12 : 13
                                font.weight: Font.DemiBold
                                font.capitalization: Font.AllUppercase
                                font.letterSpacing: 0.6
                            }
                            Item { Layout.fillWidth: true }
                            Text {
                                text: gearCard.modelData.allowed ? "3 levels" : "needs more power"
                                color: gearCard.modelData.allowed ? Theme.muted : Theme.warn
                                font.family: Theme.ui
                                font.pixelSize: card.compact ? 11 : 12
                            }
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 5
                            Repeater {
                                model: gearCard.levels
                                delegate: Button {
                                    required property int modelData
                                    objectName: "gearLevel_" + gearCard.modelData.name + "_" + modelData
                                    Layout.fillWidth: true
                                    implicitHeight: 30
                                    text: modelData + " rpm"
                                    font.pixelSize: card.compact ? 11 : 12
                                    enabled: backend.connected && !backend.smartMode
                                        && (backend.manual || backend.fixedGear)
                                        && gearCard.modelData.allowed
                                        && modelData <= backend.supplyMaxRpm
                                    highlighted: gearCard.active && backend.targetRpm === modelData
                                    onClicked: backend.writeGear(gearCard.modelData.name, modelData)
                                }
                            }
                        }
                    }
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            height: 1
            color: Theme.line
        }

        Item { Layout.fillHeight: true }

        // Standby and strip --------------------------------------------------
        RowLayout {
            Layout.fillWidth: true
            spacing: 10

            Text {
                text: "STANDBY"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 12 : 13
                font.weight: Font.DemiBold
                font.letterSpacing: 2
            }

            Item { Layout.fillWidth: true }

            Repeater {
                model: [
                    { label: "off", value: "off" },
                    { label: "instant", value: "instant" },
                    { label: "delayed", value: "delayed" }
                ]

                delegate: Rectangle {
                    required property var modelData

                    objectName: "standby_" + modelData.value
                    readonly property bool selected: backend.standby === modelData.value

                    width: 66
                    height: 28
                    radius: 8
                    color: selected ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.16) : "transparent"
                    border.width: 1
                    border.color: selected ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.45) : Theme.line

                    Text {
                        anchors.centerIn: parent
                        text: parent.modelData.label
                        color: parent.selected ? Theme.accent : Theme.muted
                        font.family: Theme.ui
                        font.pixelSize: card.compact ? 11 : 12
                    }

                    MouseArea {
                        anchors.fill: parent
                        cursorShape: Qt.PointingHandCursor
                        onClicked: backend.setStandby(parent.modelData.value)
                    }
                }
            }
        }

        Text {
            Layout.fillWidth: true
            text: "Standby is the cooler's own sleep behavior when idle: Off never sleeps, Instant sleeps right away, Delayed after a timeout. While the daemon polls every second the cooler may wake again on its own — Off is recommended with the daemon running."
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
            wrapMode: Text.WordWrap
        }

        }

        }

        Rectangle {
            objectName: "presetPartLighting"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            Layout.fillHeight: card.splitLayout
            color: card.splitLayout ? Theme.surface : "transparent"
            radius: Theme.radius
            border.width: card.splitLayout ? 1 : 0
            border.color: Theme.line
            implicitHeight: partB.implicitHeight + (card.splitLayout ? 24 : 0)

        ColumnLayout {
            id: partB
            anchors.fill: parent
            anchors.margins: card.splitLayout ? 12 : 0
            spacing: card.compact ? 8 : 12

        // Lighting ----------------------------------------------------------
        Rectangle {
            Layout.fillWidth: true
            height: 1
            color: Theme.line
        }

        RowLayout {
            Layout.fillWidth: true

            Text {
                text: "LIGHTING"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 12 : 13
                font.weight: Font.DemiBold
                font.letterSpacing: 2
            }

            Item { Layout.fillWidth: true }

            Text {
                text: "RGB POWER"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 11 : 12
                font.weight: Font.DemiBold
            }
        }

        Text {
            Layout.fillWidth: true
            text: "RGB power is confirmed by daemon status. The daemon preserves your fan mode: if the RGB command changes it, the previous cooling mode is restored and verified. Animated presets are below: sending one powers the strip on and uploads the effect without changing your fan mode. On the BS2 Pro they have not yet produced a visible change."
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
            wrapMode: Text.WordWrap
        }

        RowLayout {
            Layout.alignment: Qt.AlignRight
            spacing: 8

            Text {
                objectName: "stripSwitchLabel"
                text: backend.stripOn ? "RGB on" : "RGB off"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 12 : 13
            }

            Rectangle {
                objectName: "stripSwitch"
                width: 44
                height: 24
                radius: 12
                enabled: backend.connected
                opacity: enabled ? 1 : 0.45
                color: backend.stripOn ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.35) : Theme.surfaceHi
                border.width: 1
                border.color: backend.stripOn ? Theme.accent : Theme.line
                activeFocusOnTab: enabled
                Accessible.role: Accessible.Button
                Accessible.name: "RGB strip power"
                Accessible.description: "Turns the RGB strip on or off with device readback, preserving the fan cooling mode."

                Rectangle {
                    width: 16
                    height: 16
                    radius: 8
                    y: 4
                    x: backend.stripOn ? parent.width - width - 4 : 4
                    color: backend.stripOn ? Theme.accent : Theme.muted

                    Behavior on x {
                        NumberAnimation { duration: 140; easing.type: Easing.OutCubic }
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                    onClicked: backend.setStrip(!backend.stripOn)
                }

                Keys.onSpacePressed: backend.setStrip(!backend.stripOn)
                Keys.onReturnPressed: backend.setStrip(!backend.stripOn)
            }
        }

        Text {
            text: "RGB PRESET"
            color: Theme.muted
            font.family: Theme.ui
            font.pixelSize: card.compact ? 11 : 12
            font.weight: Font.DemiBold
            font.letterSpacing: 1
        }

        // Each card shows the strip's six LEDs lit the way the effect
        // drives them, in the same pill language as the standby selector.
        GridLayout {
            Layout.fillWidth: true
            columns: card.splitLayout ? 2 : 4
            columnSpacing: 8
            rowSpacing: 8

            Repeater {
                model: [
                    { name: "StaticSingle", label: "Static", leds: ["#0074FF", "#0074FF", "#0074FF", "#0074FF", "#0074FF", "#0074FF"] },
                    { name: "Breathing", label: "Breathing", leds: ["#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF"] },
                    { name: "Wave", label: "Wave", leds: ["#000000", "#002655", "#004DAA", "#0074FF", "#004DAA", "#002655"] },
                    { name: "Rainbow", label: "Rainbow", leds: ["#FF0000", "#FF7F00", "#FFFF00", "#00FF00", "#0000FF", "#4B0082"] },
                    { name: "Flash", label: "Flash", leds: ["#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF", "#FFFFFF"] },
                    { name: "Streaming", label: "Streaming", leds: ["#0000FF", "#007F7F", "#00FF00", "#7F7F00", "#FF0000", "#7F007F"] },
                    { name: "StaticMulti", label: "Multi-color", leds: ["#FF0000", "#00FF00", "#0000FF", "#FF0000", "#00FF00", "#0000FF"] },
                    { name: "Rotation", label: "Rotation", leds: ["#FF0000", "#00FF00", "#0000FF", "#262626", "#262626", "#262626"] }
                ]

                delegate: Rectangle {
                    required property var modelData

                    readonly property bool selected: card.selectedRgbEffect === modelData.name
                    readonly property bool presetsEnabled: backend.connected && backend.experimentalRgbEffects

                    objectName: "rgbPreset_" + modelData.name
                    Layout.fillWidth: true
                    height: card.compact ? 78 : 92
                    radius: 12
                    enabled: presetsEnabled
                    opacity: enabled ? 1 : 0.45
                    color: selected ? Qt.rgba(Theme.accent.r, Theme.accent.g, Theme.accent.b, 0.16)
                                    : (mouseArea.containsMouse ? Theme.surfaceHi : "transparent")
                    border.width: selected || activeFocus ? 2 : 1
                    border.color: selected || activeFocus
                                  ? Theme.accent : Theme.line
                    activeFocusOnTab: enabled
                    Accessible.role: Accessible.Button
                    Accessible.name: modelData.label
                    Accessible.description: "RGB preset " + modelData.label

                    function applyPreset() {
                        if (backend.sendExperimentalRgbEffect(modelData.name)) {
                            card.selectedRgbEffect = modelData.name;
                            card.presetApplied = true;
                        }
                    }

                    Keys.onReturnPressed: applyPreset()
                    Keys.onEnterPressed: applyPreset()
                    Keys.onSpacePressed: applyPreset()

                    ColumnLayout {
                        anchors.centerIn: parent
                        spacing: 3
                        // Above the card-wide MouseArea declared below, so
                        // the footer Edit button receives its clicks.
                        z: 1

                        RowLayout {
                            Layout.alignment: Qt.AlignHCenter
                            spacing: 4

                            Repeater {
                                model: parent.parent.parent.modelData.leds

                                delegate: Rectangle {
                                    required property var modelData

                                    width: card.compact ? 11 : 13
                                    height: card.compact ? 11 : 13
                                    radius: card.compact ? 5.5 : 6.5
                                    color: modelData
                                    border.width: 1
                                    border.color: Qt.rgba(0, 0, 0, 0.35)
                                }
                            }
                        }

                        Text {
                            Layout.alignment: Qt.AlignHCenter
                            text: parent.parent.modelData.label
                            color: parent.parent.selected ? Theme.accent : Theme.muted
                            font.family: Theme.ui
                            font.pixelSize: card.compact ? 11 : 12
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 6

                            Text {
                                objectName: "presetBadge_" + parent.parent.parent.modelData.name
                                Layout.fillWidth: true
                                text: {
                                    backend.presetOverridesVersion;
                                    var customName = backend.presetCustomName(parent.parent.parent.modelData.name);
                                    return customName.length > 0 ? customName : "Default";
                                }
                                color: Theme.muted
                                font.family: Theme.ui
                                font.pixelSize: 9
                                elide: Text.ElideRight
                            }

                            Rectangle {
                                width: 36
                                height: 18
                                radius: 9
                                z: 2
                                color: Theme.surfaceHi
                                border.width: 1
                                border.color: Theme.line
                                objectName: "presetEdit_" + parent.parent.parent.modelData.name

                                Text {
                                    anchors.centerIn: parent
                                    text: "Edit"
                                    color: Theme.muted
                                    font.family: Theme.ui
                                    font.pixelSize: 10
                                }

                                MouseArea {
                                    anchors.fill: parent
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: presetEditor.openFor(parent.parent.parent.parent.modelData.name)
                                }
                            }
                        }
                    }

                    MouseArea {
                        id: mouseArea
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor
                        onClicked: parent.applyPreset()
                    }
                }
            }
        }

        Item { Layout.fillHeight: true }

        RowLayout {
            Layout.fillWidth: true
            spacing: 8

            Text {
                text: "Speed"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 11 : 12
            }

            Slider {
                objectName: "rgbEffectSpeed"
                Layout.fillWidth: true
                from: 1
                to: 100
                value: backend.rgbEffectSpeed
                enabled: backend.connected && backend.experimentalRgbEffects
                Accessible.name: "RGB preset speed"
                onMoved: backend.setRgbEffectSpeed(Math.round(value))
                onPressedChanged: {
                    if (!pressed && card.presetApplied)
                        backend.sendExperimentalRgbEffect(card.selectedRgbEffect);
                }
            }

            Text {
                text: Math.round(backend.rgbEffectSpeed) + "%"
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 11 : 12
            }
        }

        RowLayout {
            Layout.fillWidth: true
            spacing: 8

            Text {
                Layout.fillWidth: true
                text: !backend.experimentalRgbEffects
                      ? "Connect over USB to enable RGB presets."
                      : (backend.transport === "bluetooth"
                         ? "Effects upload over USB only; on Bluetooth the daemon rejects the upload without touching the fan."
                         : "Tap a preset to apply · Edit for its colors — fan mode preserved.")
                color: Theme.muted
                font.family: Theme.ui
                font.pixelSize: card.compact ? 11 : 12
                wrapMode: Text.WordWrap
            }

        }

        }

        }
    }
}
