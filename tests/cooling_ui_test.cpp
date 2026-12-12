#include "backend.h"

#include <QColor>
#include <QFile>
#include <QJsonArray>
#include <QStandardPaths>
#include <QJsonDocument>
#include <QLocalServer>
#include <QPointer>
#include <QQmlContext>
#include <QQmlEngine>
#include <QQuickItem>
#include <QQuickView>
#include <QQmlComponent>
#include <QSignalSpy>
#include <QTemporaryDir>
#include <QTest>
#include <memory>

class CoolingUiTest : public QObject
{
    Q_OBJECT

private:
    QTemporaryDir directory;
    QLocalServer server;
    QPointer<QLocalSocket> stream;
    QList<QByteArray> requests;
    std::unique_ptr<Backend> backend;
    std::unique_ptr<QQuickView> view;
    const QStringList gearNames{"quiet", "standard", "strong", "overclock"};
    QList<QColor> inactiveGearColors;

    // Repeater delegates belong to the visual tree, not necessarily the QObject tree.
    QQuickItem *item(const QString &name, QQuickItem *parent = nullptr) const
    {
        if (!parent)
            parent = view->contentItem();
        if (!parent)
            return nullptr;
        if (parent->objectName() == name)
            return parent;
        for (auto *child : parent->childItems()) {
            if (auto *found = item(name, child))
                return found;
        }
        return nullptr;
    }

    void report(const QJsonObject &reply)
    {
        QSignalSpy changed(backend.get(), &Backend::changed);
        stream->write(QJsonDocument(reply).toJson(QJsonDocument::Compact) + '\n');
        stream->flush();
        QTRY_COMPARE(changed.count(), 1);
    }

    void checkUi(bool smart, bool manual, const QString &gear, const QString &status)
    {
        auto *automatic = item("automaticMode");
        auto *manualMode = item("manualMode");
        QVERIFY(automatic);
        QVERIFY(manualMode);
        QCOMPARE(automatic->property("selected").toBool(), smart);
        QCOMPARE(manualMode->property("selected").toBool(), manual || (!smart && backend->fixedGear()));
        // Check the rendered rectangle properties too, not just the selection flags.
        QCOMPARE(automatic->property("color").value<QColor>().alpha() > 0, smart);
        QCOMPARE(manualMode->property("color").value<QColor>().alpha() > 0, manual || (!smart && backend->fixedGear()));
        for (int i = 0; i < gearNames.size(); ++i) {
            auto *card = item("gear_" + gearNames[i]);
            QVERIFY(card);
            QCOMPARE(card->property("active").toBool(), gearNames[i] == gear);
            QCOMPARE(card->property("color").value<QColor>() != inactiveGearColors[i],
                     gearNames[i] == gear);
        }
        auto *label = item("coolingStatus");
        QVERIFY(label);
        QCOMPARE(label->property("text").toString(), status);
    }

    void click(const QString &name)
    {
        auto *control = item(name);
        QVERIFY2(control, qPrintable(name));
        QVERIFY(control->isVisible());
        QVERIFY(control->isEnabled());
        const QPoint position = control->mapToScene(
            QPointF(control->width() / 2, control->height() / 2)).toPoint();
        QVERIFY(QRect(QPoint(), view->size()).contains(position));
        QTest::mouseClick(view.get(), Qt::LeftButton, Qt::NoModifier, position);
    }

    void deviceHelpHintFollowsConnectionState()
    {
        auto *hint = item("deviceHelpHint");
        QVERIFY(hint);
        QTRY_VERIFY(hint->isVisible());
        auto *pill = item("updateAvailablePill");
        QVERIFY(pill);
        QVERIFY(!pill->isVisible());
        auto *dialog = item("updateDialog");
        QVERIFY(dialog);
        QVERIFY(!dialog->isVisible());
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true}});
        QTRY_VERIFY(!hint->isVisible());
    }

    void openDraft()
    {
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true},
                {"target_rpm", 1700}, {"curve_preset", "quiet"}, {"supply_max_rpm", 2700}});
        click("editCustomCurve");
        QTRY_VERIFY(item("customCurveApply") && item("customCurveApply")->isVisible());
        QVERIFY(!item("customCurveApply")->isEnabled());
        QVERIFY(!item("curveTemperature_8"));
        QVERIFY(!item("curveRpm_8"));
        // Enter through the rendered fields, including a falling RPM segment.
        for (int i = 0; i < 8; ++i) {
            const auto name = QString("curveRpm_%1").arg(i);
            click(name);
            QTest::keyClick(view.get(), Qt::Key_A, Qt::ControlModifier);
            for (const QChar digit : QString::number(i == 0 ? 2700 : 500))
                QTest::keyClick(view.get(), static_cast<Qt::Key>(Qt::Key_0 + digit.digitValue()));
        }
        QTRY_VERIFY(item("customCurveApply")->isEnabled());
        QVERIFY(requests.isEmpty());
    }

private slots:
    void init()
    {
        QVERIFY(directory.isValid());
        // Isolate persisted config (gui-state/preset-colors/custom curve)
        // per test: Backend loads it at construction.
        qputenv("XDG_CONFIG_HOME", directory.path().toUtf8());
        const QString configDir =
            QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation);
        QFile::remove(configDir + QStringLiteral("/gui-state.json"));
        QFile::remove(configDir + QStringLiteral("/preset-colors.json"));
        QFile::remove(configDir + QStringLiteral("/custom-curve.json"));
        // A failed init() skips cleanup(), so a previous server may still be
        // listening when the next data row starts.
        if (server.isListening())
            server.close();
        QVERIFY(server.listen(directory.filePath("daemon.sock")));
        connect(&server, &QLocalServer::newConnection, this, [this] {
            while (auto *socket = server.nextPendingConnection()) {
                connect(socket, &QLocalSocket::readyRead, this, [this, socket] {
                    while (socket->canReadLine()) {
                        const auto line = socket->readLine();
                        QJsonParseError error;
                        const auto document = QJsonDocument::fromJson(line, &error);
                        QCOMPARE(error.error, QJsonParseError::NoError);
                        QVERIFY(document.isObject());
                        if (document.object().value("request") == QLatin1String("subscribe"))
                            stream = socket;
                        requests.append(line);
                    }
                });
            }
        });
        backend = std::make_unique<Backend>();
        // Set before start: neither command nor subscription can reach a real daemon.
        backend->setSocketPath(server.fullServerName());
        backend->start();
        QTRY_COMPARE(requests.size(), 5);
        QVERIFY(stream);
        QCOMPARE(backend->socketPath(), server.fullServerName());
        requests.clear();

        view = std::make_unique<QQuickView>();
        // Prefer this executable's module over the application's adjacent build module.
        view->engine()->addImportPath("qrc:/qt/qml");
        view->rootContext()->setContextProperty("backend", backend.get());
        view->setResizeMode(QQuickView::SizeRootObjectToView);
        view->resize(640, 800);
        view->setSource(QUrl("qrc:/qt/qml/FlydigiSpace/qml/Controls.qml"));
        QCOMPARE(view->status(), QQuickView::Ready);
        QVERIFY(view->rootObject());
        view->show();
        QVERIFY(QTest::qWaitForWindowExposed(view.get()));

        report({{"reply", "gears"}, {"gears", QJsonArray{
            QJsonObject{{"name", "quiet"}, {"rpm", 1700}, {"allowed", true}},
            QJsonObject{{"name", "standard"}, {"rpm", 2400}, {"allowed", true}},
            QJsonObject{{"name", "strong"}, {"rpm", 3000}, {"allowed", true}},
            QJsonObject{{"name", "overclock"}, {"rpm", 3700}, {"allowed", true}}
        }}});
        for (const auto &name : gearNames) {
            auto *card = item("gear_" + name);
            QVERIFY(card);
            QVERIFY(!card->property("active").toBool());
            inactiveGearColors.append(card->property("color").value<QColor>());
        }
        checkUi(false, false, {}, "cooling mode not reported as active");
    }

    void cleanup()
    {
        view.reset();
        backend.reset();
        server.close();
        server.disconnect(this);
        const auto sockets = server.findChildren<QLocalSocket *>();
        for (auto *socket : sockets)
            delete socket;
        requests.clear();
        inactiveGearColors.clear();
    }

    void lightingSwitchMouseAndReadback()
    {
        view->resize(640, 1200);
        report({{"reply", "status"}, {"connected", true}, {"lighting", QJsonObject{
            {"mode", QJsonObject{{"mode", "static"}, {"color", QJsonObject{
                {"r", 18}, {"g", 52}, {"b", 86}}}}}, {"brightness", 65}, {"indicators", false}}}});
        auto *toggle = item("stripSwitch");
        QVERIFY(toggle);
        QVERIFY(toggle->isEnabled());
        QVERIFY(backend->stripOn());
        QCOMPARE(item("stripSwitchLabel")->property("text").toString(), QString("RGB on"));
        click("stripSwitch");
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.last(), QByteArray(
            "{\"lighting\":{\"brightness\":65,\"indicators\":false,\"mode\":{\"mode\":\"off\"}},\"request\":\"set_lighting\"}\n"));
        QVERIFY(!backend->stripOn());
        QCOMPARE(item("stripSwitchLabel")->property("text").toString(), QString("RGB off"));
        click("stripSwitch");
        QTRY_COMPARE(requests.size(), 2);
        QCOMPARE(requests.last(), QByteArray(
            "{\"lighting\":{\"brightness\":65,\"indicators\":false,\"mode\":{\"color\":{\"b\":86,\"g\":52,\"r\":18},\"mode\":\"static\"}},\"request\":\"set_lighting\"}\n"));
        QVERIFY(backend->stripOn());
        // Rapid triple press must not stick or snap back: backend state
        // flips synchronously per click and the debounce sends one request.
        click("stripSwitch");
        click("stripSwitch");
        click("stripSwitch");
        QTRY_COMPARE(requests.size(), 3);
        QCOMPARE(requests.last(), QByteArray(
            "{\"lighting\":{\"brightness\":65,\"indicators\":false,\"mode\":{\"mode\":\"off\"}},\"request\":\"set_lighting\"}\n"));
        QVERIFY(!backend->stripOn());
        // Readback must still update the toggle after user interaction.
        for (const auto &mode : {QString("off"), QString("effect"), QString("static"), QString("off")}) {
            report({{"reply", "status"}, {"connected", true}, {"lighting", QJsonObject{
                {"mode", QJsonObject{{"mode", mode}}}}}});
            QCOMPARE(backend->stripOn(), mode != "off");
            QCOMPARE(item("stripSwitchLabel")->property("text").toString(), mode != "off"
                ? QString("RGB on") : QString("RGB off"));
        }
        QTest::qWait(200);
        QCOMPARE(requests.size(), 3); // Readback never sends another request.
        QCOMPARE(backend->lightColor(), QString("#123456"));
        QCOMPARE(backend->lightBrightness(), 65);
        QVERIFY(!backend->lightIndicators());
        // Daemon-reported strip power syncs the toggle when no lighting
        // config accompanies it (e.g. first status after a restart).
        report({{"reply", "status"}, {"connected", true}, {"strip_on", true}});
        QVERIFY(backend->stripOn());
        report({{"reply", "status"}, {"connected", true}, {"strip_on", false}});
        QVERIFY(!backend->stripOn());
    }

    void experimentalPresetsApplyOnTap()
    {
        // Tap-to-apply: no Send button, no confirmation dialog. Tapping a
        // card uploads that preset immediately at the slider speed.
        view->resize(640, 1200);
        report({{"reply", "status"}, {"connected", true}});
        QVERIFY(item("rgbPreset_Rainbow"));
        QVERIFY(!item("rgbPreset_Rainbow")->isEnabled());
        QVERIFY(!item("rgbEffectSend"));
        QVERIFY(!view->findChild<QObject *>(QStringLiteral("rgbEffectConfirmation")));
        QCOMPARE(requests.size(), 0);

        // Capability on a USB cable: presets apply on tap even in Auto.
        report({{"reply", "status"}, {"connected", true}, {"experimental_rgb_effects", true},
                {"smart_mode", true}, {"fixed_gear", false}, {"transport", "cable"}});
        QVERIFY(backend->smartMode());
        QVERIFY(item("rgbPreset_Rainbow")->isEnabled());
        QVERIFY(item("rgbEffectSpeed"));
        backend->setRgbEffectSpeed(95);
        QCOMPARE(backend->rgbEffectSpeed(), 95);
        backend->setRgbEffectSpeed(100);
        click("rgbPreset_Rainbow");
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.last(), QByteArray(
            "{\"experimental\":true,\"lighting\":{\"effect\":\"Rainbow\",\"mode\":{\"mode\":\"effect\"},\"speed\":10},\"request\":\"set_lighting\"}\n"));
        // The daemon powers the strip on for the upload; reflect that.
        QVERIFY(backend->stripOn());
        QVERIFY(item("rgbPreset_Rainbow")->property("selected").toBool());

        // Releasing the speed slider reapplies the current preset.
        auto *slider = item("rgbEffectSpeed");
        QVERIFY(slider);
        const QPoint sliderPos = slider->mapToScene(
            QPointF(slider->width() * 0.8, slider->height() / 2)).toPoint();
        QTest::mousePress(view.get(), Qt::LeftButton, Qt::NoModifier, sliderPos);
        QTest::mouseMove(view.get(), QPoint(sliderPos.x() - 20, sliderPos.y()));
        QTest::mouseRelease(view.get(), Qt::LeftButton, Qt::NoModifier,
                            QPoint(sliderPos.x() - 20, sliderPos.y()));
        QTRY_COMPARE(requests.size(), 2);
        QVERIFY(requests.last().contains("\"effect\":\"Rainbow\""));
        QVERIFY(requests.last().contains("\"speed\":"));

        // Per-preset colors: a saved override rides along on tap-apply.
        backend->setPresetColors(QStringLiteral("StaticSingle"),
                                 QVariantList{QStringLiteral("#0000FF")});
        QVERIFY(backend->hasPresetColorOverride(QStringLiteral("StaticSingle")));
        click("rgbPreset_StaticSingle");
        QTRY_COMPARE(requests.size(), 3);
        QVERIFY(requests.last().contains("\"effect\":\"StaticSingle\""));
        QVERIFY(requests.last().contains("\"colors\":[{\"b\":255,\"g\":0,\"r\":0}]"));
        QCOMPARE(backend->presetEffect(), QStringLiteral("StaticSingle"));

        // Editor dialog: HSV picker recolors the selected chip, name +
        // Apply saves it, and the card badge shows the saved name.
        click("presetEdit_StaticSingle");
        auto *editor = view->findChild<QObject *>(QStringLiteral("presetEditorDialog"));
        QVERIFY(editor);
        QTRY_VERIFY(editor->property("visible").toBool());
        // Preview loops over the official frame count (LoopEnd+1), not all
        // ten slots: StaticSingle is a single held frame, no black tail.
        QCOMPARE(editor->property("loopLength").toInt(), 1);
        QVERIFY(item("presetEditorReset"));
        QVERIFY(item("presetEditorApply"));
        QVERIFY(item("presetPicker"));
        QVERIFY(item("presetPickerHue"));
        auto *hue = item("presetPickerHue");
        const QPoint huePos = hue->mapToScene(QPointF(2, hue->height() / 2)).toPoint();
        QTest::mousePress(view.get(), Qt::LeftButton, Qt::NoModifier, huePos);
        QTest::mouseRelease(view.get(), Qt::LeftButton, Qt::NoModifier, huePos);
        const QVariantList draft = editor->property("draftColors").toList();
        QVERIFY(!draft.isEmpty());
        QVERIFY(draft.first().toString() != QStringLiteral("#0000FF"));
        item("presetEditorName")->setProperty("text", QStringLiteral("Azul pro"));
        click("presetEditorApply");
        QTRY_COMPARE(requests.size(), 4);
        QVERIFY(requests.last().contains("\"effect\":\"StaticSingle\""));
        QCOMPARE(item("presetBadge_StaticSingle")->property("text").toString(),
                 QStringLiteral("Azul pro"));
        click("presetEdit_StaticSingle");
        QTRY_VERIFY(editor->property("visible").toBool());
        // A fresh white chip must take color from the Hue slider alone:
        // saturation starts at 0, so the picker raises it on hue drags.
        click("presetEditorAdd");
        QTest::qWait(150); // let the Flow layout settle after the new chip
        click("presetChip_1");
        QVERIFY(item("presetSwatch_blue"));
        auto *hueSlider = item("presetPickerHue");
        QVERIFY(hueSlider);
        const QPoint hueRight = hueSlider->mapToScene(
            QPointF(hueSlider->width() - 2, hueSlider->height() / 2)).toPoint();
        QTest::mousePress(view.get(), Qt::LeftButton, Qt::NoModifier, hueRight);
        QTest::mouseRelease(view.get(), Qt::LeftButton, Qt::NoModifier, hueRight);
        const QVariantList draftAfterAdd = editor->property("draftColors").toList();
        QVERIFY(draftAfterAdd.size() > 1);
        QVERIFY(draftAfterAdd.at(1).toString() != QStringLiteral("#FFFFFF"));
        click("presetEditorReset");
        QVERIFY(!backend->hasPresetColorOverride(QStringLiteral("StaticSingle")));
        QCOMPARE(item("presetBadge_StaticSingle")->property("text").toString(),
                 QStringLiteral("Default"));
        QTest::keyClick(view.get(), Qt::Key_Escape);
        QTRY_VERIFY(!editor->property("visible").toBool());
        QCOMPARE(requests.size(), 4);

        // Loop lengths follow the firmware conversion per effect.
        backend->setRgbEffectSpeed(100);
        click("presetEdit_Rainbow");
        QTRY_VERIFY(editor->property("visible").toBool());
        QCOMPARE(editor->property("loopLength").toInt(), 7);
        // Preview pace tracks the device LoopTime for the draft speed
        // (100% here, set earlier): (101 - 100) * 80ms per frame.
        auto *previewTimer = view->findChild<QObject *>(QStringLiteral("presetPreviewTimer"));
        QVERIFY(previewTimer);
        QCOMPARE(previewTimer->property("interval").toInt(), 80);
        QTest::keyClick(view.get(), Qt::Key_Escape);
        QTRY_VERIFY(!editor->property("visible").toBool());
        click("presetEdit_Breathing");
        QTRY_VERIFY(editor->property("visible").toBool());
        QCOMPARE(editor->property("loopLength").toInt(), 2);
        QTest::keyClick(view.get(), Qt::Key_Escape);
        QTRY_VERIFY(!editor->property("visible").toBool());
        QCOMPARE(requests.size(), 4);

        // Capability revoked: cards disable and taps send nothing.
        report({{"reply", "status"}, {"connected", true}});
        QVERIFY(!backend->experimentalRgbEffects());
        QVERIFY(!item("rgbPreset_Rainbow")->isEnabled());
        QVERIFY(!backend->sendExperimentalRgbEffect(QStringLiteral("StaticSingle")));
        QCOMPARE(requests.size(), 4);

        report({{"reply", "status"}, {"connected", false}, {"experimental_rgb_effects", true}});
        QVERIFY(!backend->experimentalRgbEffects());
        QVERIFY(!backend->sendExperimentalRgbEffect(QStringLiteral("StaticSingle")));
        QCOMPARE(requests.size(), 4);
    }

    void curvePresetSelectionEngagesAuto()
    {
        // Quiet/Performance select a curve AND resume Auto, so they must be
        // clickable while Manual is active, not only in Smart mode.
        view->resize(640, 1200);
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", false},
                {"fixed_gear", true}, {"target_rpm", 2400}, {"curve_preset", "performance"}});
        QVERIFY(!backend->smartMode());
        auto *quiet = item("curvePreset_quiet");
        QVERIFY(quiet);
        QVERIFY(quiet->isEnabled());
        click("curvePreset_quiet");
        QTRY_VERIFY(!requests.isEmpty());
        bool sentPreset = false;
        bool sentAuto = false;
        for (const auto &line : requests) {
            sentPreset |= line.contains("\"preset\":\"quiet\"");
            sentAuto |= line.contains("\"request\":\"set_automatic\"");
        }
        QVERIFY(sentPreset);
        QVERIFY(sentAuto);
        QVERIFY(backend->smartMode());
        QVERIFY(item("curvePreset_quiet")->property("highlighted").toBool());
        // Daemon status polls carry curve_preset; the highlight must
        // survive them instead of flickering off between get_config calls.
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true},
                {"curve_preset", "quiet"}});
        QVERIFY(item("curvePreset_quiet")->property("highlighted").toBool());
    }

    void unsupportedLightingModesAreHidden()
    {
        view->resize(640, 1200);
        report({{"reply", "status"}, {"connected", true}});
        auto *toggle = item("stripSwitch");
        QVERIFY(toggle);
        QVERIFY(toggle->isEnabled());
        QVERIFY(!item("lightMode_off"));
        QVERIFY(!item("lightMode_static"));
        QVERIFY(!item("lightMode_effect"));
        QVERIFY(!backend->stripOn());
        QCOMPARE(requests.size(), 0);
    }

    void standbySelectionSendsCommand()
    {
        view->resize(640, 1200);
        report({{"reply", "status"}, {"connected", true}, {"standby", "off"}});
        QCOMPARE(backend->standby(), QString("off"));
        QVERIFY(item("standby_delayed"));
        click("standby_delayed");
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.last(), QByteArray(
            "{\"request\":\"set_standby\",\"standby\":\"delayed\"}\n"));
        // Readback drives the segment, not just the optimistic click.
        report({{"reply", "status"}, {"connected", true}, {"standby", "instant"}});
        QCOMPARE(backend->standby(), QString("instant"));
    }

    void lightingSwitchKeyboardAndDisconnect()
    {
        view->resize(640, 1200);
        auto *toggle = item("stripSwitch");
        QVERIFY(toggle);
        report({{"reply", "status"}, {"connected", true}});
        QVERIFY(toggle->isEnabled());
        toggle->forceActiveFocus(Qt::TabFocusReason);
        QVERIFY(toggle->hasActiveFocus());
        QTest::keyClick(view.get(), Qt::Key_Space);
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.last(), QByteArray(
            "{\"lighting\":{\"brightness\":100,\"indicators\":true,\"mode\":{\"color\":{\"b\":238,\"g\":211,\"r\":34},\"mode\":\"static\"}},\"request\":\"set_lighting\"}\n"));
        QVERIFY(backend->stripOn());
        QTest::keyClick(view.get(), Qt::Key_Space);
        QTRY_COMPARE(requests.size(), 2);
        QCOMPARE(requests.last(), QByteArray(
            "{\"lighting\":{\"brightness\":100,\"indicators\":true,\"mode\":{\"mode\":\"off\"}},\"request\":\"set_lighting\"}\n"));
        QVERIFY(!backend->stripOn());
        report({{"reply", "status"}, {"connected", false}});
        QVERIFY(!toggle->isEnabled());
        QSignalSpy changed(backend.get(), &Backend::changed);
        const auto position = toggle->mapToScene(
            QPointF(toggle->width() / 2, toggle->height() / 2)).toPoint();
        QTest::mouseClick(view.get(), Qt::LeftButton, Qt::NoModifier, position);
        QTest::keyClick(view.get(), Qt::Key_Space);
        QTest::qWait(200);
        QCOMPARE(requests.size(), 2);
        QCOMPARE(changed.count(), 0);
        QVERIFY(!backend->stripOn());
        QCOMPARE(backend->lightMode(), QString("off"));
        QCOMPARE(backend->lightColor(), QString("#22D3EE"));
        QCOMPARE(backend->lightBrightness(), 100);
        QVERIFY(backend->lightIndicators());
        report({{"reply", "status"}, {"connected", true}});
        QVERIFY(toggle->isEnabled());
    }

    void automaticClickWaitsForStatus()
    {
        report({{"reply", "status"}, {"fixed_gear", true}, {"target_rpm", 1700},
                {"curve_preset", "quiet"}});
        checkUi(false, false, "quiet", "fixed gear: 1700 rpm");
        auto *mouse = item("automaticMouseArea");
        QVERIFY(mouse);
        QVERIFY(mouse->isVisible());
        QVERIFY(mouse->isEnabled());
        QVERIFY(mouse->width() > 0 && mouse->height() > 0);
        const QPoint position = mouse->mapToScene(
            QPointF(mouse->width() / 2, mouse->height() / 2)).toPoint();
        QVERIFY(view->geometry().size().isValid());
        QVERIFY(QRect(QPoint(), view->size()).contains(position));
        QSignalSpy changed(backend.get(), &Backend::changed);
        QTest::mouseClick(view.get(), Qt::LeftButton, Qt::NoModifier, position);
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.first(), QByteArray("{\"request\":\"set_automatic\"}\n"));
        QCOMPARE(changed.count(), 0);
        checkUi(false, false, "quiet", "fixed gear: 1700 rpm");

        report({{"reply", "status"}, {"smart_mode", true}, {"target_rpm", 1700}});
        checkUi(true, false, {}, "Smart Speed active");
        QCOMPARE(requests.size(), 1);
    }

    void curvePresets()
    {
        report({{"reply", "status"}, {"connected", true}, {"fixed_gear", true},
                {"target_rpm", 1700}, {"curve_preset", "quiet"}});
        QVERIFY(item("curvePreset_quiet"));
        QVERIFY(item("curvePreset_quiet")->property("highlighted").toBool());
        // Presets are selectable in Manual; choosing one resumes Auto.
        // The active preset is already "quiet", so only Auto resumes.
        QVERIFY(item("curvePreset_quiet")->isEnabled());
        click("curvePreset_quiet");
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.at(0), QByteArray("{\"request\":\"set_automatic\"}\n"));
        QVERIFY(item("curvePreset_quiet")->property("highlighted").toBool());
        requests.clear();
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true}});
        checkUi(true, false, {}, "Smart Speed active");
        for (const auto &name : {QString("performance"), QString("quiet")}) {
            requests.clear();
            click("curvePreset_" + name);
            QTRY_COMPARE(requests.size(), 1);
            QCOMPARE(requests.first(), QByteArray("{\"preset\":\"") + name.toUtf8()
                     + "\",\"request\":\"set_curve_preset\"}\n");
            // Highlight follows daemon readback, not the optimistic request.
            checkUi(true, false, {}, "Smart Speed active");
            click("curvePreset_" + name);
            QTest::qWait(20);
            QCOMPARE(requests.size(), 1);
        }
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true},
                {"curve_preset", "performance"}});
        QVERIFY(item("curvePreset_performance")->property("highlighted").toBool());
        QVERIFY(!item("curvePreset_quiet")->property("highlighted").toBool());
        checkUi(true, false, {}, "Smart Speed active");
    }

    void savedCustomCanBeEditedAndActivated()
    {
        QTemporaryDir savedDirectory;
        QVERIFY(savedDirectory.isValid());
        qputenv("XDG_CONFIG_HOME", savedDirectory.path().toUtf8());
        openDraft();
        click("customCurveSave");
        QVERIFY(requests.isEmpty());
        QTest::keyClick(view.get(), Qt::Key_Escape);
        click("editCustomCurve");
        QTRY_VERIFY(item("curveRpm_0") && item("curveRpm_0")->isVisible());
        QCOMPARE(item("curveRpm_0")->property("text").toString(), QString("2700"));
        QCOMPARE(item("curveRpm_7")->property("text").toString(), QString("500"));
        QTest::keyClick(view.get(), Qt::Key_Escape);
        click("curvePreset_custom");
        QTRY_COMPARE(requests.size(), 1);
        const auto request = QJsonDocument::fromJson(requests.first()).object();
        QCOMPARE(request.value("request").toString(), QString("set_curve_preset"));
        QCOMPARE(request.value("preset").toString(), QString("custom"));
        QJsonArray points;
        for (int i = 0; i < 8; ++i)
            points.append(QJsonObject{{"temp_c", 30 + i * 10}, {"rpm", i == 0 ? 2700 : 500}});
        QCOMPARE(request.value("points").toArray(), points);
    }

    void customWithoutSavedCurveOpensEditor()
    {
        qputenv("XDG_CONFIG_HOME", directory.path().toUtf8());
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true}});
        click("curvePreset_custom");
        QTRY_VERIFY(item("customCurveApply") && item("customCurveApply")->isVisible());
        QVERIFY(requests.isEmpty());
    }

    void customCurveSubmission()
    {
        QVERIFY(item("editCustomCurve"));
        openDraft();
        QSignalSpy changed(backend.get(), &Backend::changed);
        click("customCurveApply");
        QTRY_COMPARE(requests.size(), 1);
        QJsonArray points;
        for (int i = 0; i < 8; ++i)
            points.append(QJsonObject{{"temp_c", 30 + i * 10}, {"rpm", i == 0 ? 2700 : 500}});
        QCOMPARE(requests.first(), QJsonDocument(QJsonObject{{"request", "set_curve_preset"},
            {"preset", "custom"}, {"points", points}}).toJson(QJsonDocument::Compact) + '\n');
        QCOMPARE(changed.count(), 0);
        checkUi(true, false, {}, "Smart Speed active");
        QCOMPARE(item("customCurveFeedback")->property("text").toString(),
                 QString("Submitted; awaiting daemon confirmation."));
        report({{"reply", "error"}, {"message", "curve rejected"}});
        QCOMPARE(item("customCurveProblem")->property("text").toString(), QString("curve rejected"));
        checkUi(true, false, {}, "Smart Speed active");
        QCOMPARE(requests.size(), 1);
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true},
                {"curve_preset", "custom"}});
        checkUi(true, false, {}, "Smart Speed active");
        QVERIFY(item("curvePreset_custom")->property("highlighted").toBool());
    }

    void invalidDraft_data()
    {
        QTest::addColumn<QString>("field");
        QTest::addColumn<QString>("text");
        QTest::newRow("empty") << "curveRpm_0" << "";
        QTest::newRow("temp-low") << "curveTemperature_0" << "29";
        QTest::newRow("temp-high") << "curveTemperature_7" << "101";
        QTest::newRow("duplicate") << "curveTemperature_1" << "30";
        QTest::newRow("descending") << "curveTemperature_2" << "39";
        QTest::newRow("fractional-temp") << "curveTemperature_1" << "40.5";
        QTest::newRow("rpm-low") << "curveRpm_0" << "499";
        QTest::newRow("rpm-high") << "curveRpm_0" << "2701";
        QTest::newRow("fractional-rpm") << "curveRpm_0" << "500.5";
        QTest::newRow("nonnumeric") << "curveRpm_0" << "oops";
    }

    void invalidDraft()
    {
        QFETCH(QString, field);
        QFETCH(QString, text);
        QVERIFY(item("editCustomCurve"));
        openDraft();
        QSignalSpy changed(backend.get(), &Backend::changed);
        QVERIFY(item(field)->setProperty("text", text));
        QTRY_VERIFY(!item("customCurveApply")->isEnabled());
        QTest::qWait(20);
        QVERIFY(requests.isEmpty());
        QCOMPARE(changed.count(), 0);
        QCOMPARE(backend->curvePreset(), QString("quiet"));
        checkUi(true, false, {}, "Smart Speed active");
    }

    void draftSurvivesSupplyChangeAndDisconnect()
    {
        QVERIFY(item("editCustomCurve"));
        openDraft();
        report({{"reply", "status"}, {"connected", true}, {"supply_max_rpm", 2000}});
        QTRY_VERIFY(!item("customCurveApply")->isEnabled());
        QCOMPARE(item("curveRpm_0")->property("text").toString(), QString("2700"));
        report({{"reply", "status"}, {"connected", true}, {"supply_max_rpm", 4000}});
        QVERIFY(item("curveRpm_0")->setProperty("text", "4000"));
        QTRY_VERIFY(item("customCurveApply")->isEnabled());
        QVERIFY(item("curveRpm_0")->setProperty("text", "4001"));
        QTRY_VERIFY(!item("customCurveApply")->isEnabled());
        QVERIFY(item("curveRpm_0")->setProperty("text", "4000"));
        report({{"reply", "status"}, {"connected", false}});
        QTRY_VERIFY(!item("customCurveApply")->isEnabled());
        QVERIFY(!item("curvePreset_performance")->isEnabled());
        QCOMPARE(item("curveRpm_0")->property("text").toString(), QString("4000"));
        QVERIFY(requests.isEmpty());
    }

    void manualUsesStoredGearsOnly()
    {
        report({{"reply", "status"}, {"connected", true}, {"smart_mode", true},
                {"supply_max_rpm", 2700}});
        QVERIFY(!item("gearLevel_standard_2400")->isEnabled());
        click("manualMouseArea");
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.first(), QByteArray("{\"gear\":\"standard\",\"request\":\"set_gear\",\"rpm\":2400}\n"));
        report({{"reply", "status"}, {"connected", true}, {"fixed_gear", true}, {"target_rpm", 2400}});
        QVERIFY(item("manualMode")->property("selected").toBool());
        QVERIFY(item("gearLevel_standard_2400")->isEnabled());
        // Curve presets and the editor stay available in Manual; choosing
        // a preset resumes Auto (see curvePresets).
        QVERIFY(item("editCustomCurve")->isEnabled());
        QVERIFY(item("curvePreset_quiet")->isEnabled());
    }

    void closingDraftPreservesManualAndGearControls()
    {
        openDraft();
        QTest::keyClick(view.get(), Qt::Key_Escape);
        QTRY_VERIFY(!item("customCurveApply") || !item("customCurveApply")->isVisible());
        QVERIFY(requests.isEmpty());
        click("manualMouseArea");
        QTRY_COMPARE(requests.size(), 1);
        QCOMPARE(requests.first(), QByteArray("{\"gear\":\"standard\",\"request\":\"set_gear\",\"rpm\":2400}\n"));
        report({{"reply", "status"}, {"fixed_gear", true}, {"target_rpm", 2400}});
        checkUi(false, true, "standard", "fixed gear: 2400 rpm");
    }

    void manualGearLevelsAreRenderedExactly()
    {
        report({{"reply", "status"}, {"connected", true}, {"fixed_gear", true}});
        const QList<QPair<QString, QList<int>>> expected{
            {"quiet", {1300, 1700, 1900}},
            {"standard", {2100, 2400, 2700}},
            {"strong", {2800, 3000, 3300}},
            {"overclock", {3500, 3700, 4000}},
        };

        for (const auto &gear : expected) {
            for (const int rpm : gear.second) {
                auto *level = item("gearLevel_" + gear.first + "_" + QString::number(rpm));
                QVERIFY(level);
                QCOMPARE(level->property("text").toString(), QString::number(rpm) + " rpm");
                QVERIFY(level->isEnabled());
            }
        }
        QVERIFY(requests.isEmpty());
    }

    void rpmModeIndicatorUsesReadbackLabel()
    {
        QQmlComponent component(view->engine(),
                                QUrl("qrc:/qt/qml/FlydigiSpace/qml/Gauge.qml"));
        QVERIFY2(component.status() == QQmlComponent::Ready,
                 qPrintable(component.errorString()));
        std::unique_ptr<QObject> gauge(component.create());
        QVERIFY(gauge);

        const QStringList labels{"OFFLINE", "MANUAL", "AUTO", "GEAR", "UNKNOWN"};
        for (const auto &label : labels) {
            gauge->setProperty("modeLabel", label);
            QCOMPARE(gauge->property("modeLabel").toString(), label);
        }
        auto *indicator = gauge->findChild<QQuickItem *>("rpmModeIndicator");
        QVERIFY(indicator);
        QCOMPARE(indicator->property("width").toReal() > 0, true);
    }

    void reportedModes_data()
    {
        QTest::addColumn<QJsonObject>("fields");
        QTest::addColumn<bool>("smart");
        QTest::addColumn<bool>("manual");
        QTest::addColumn<QString>("gear");
        QTest::addColumn<QString>("status");
        QTest::newRow("smart") << QJsonObject{{"smart_mode", true}}
            << true << false << QString() << QString("Smart Speed active");
        QTest::newRow("fixed-matching") << QJsonObject{{"fixed_gear", true}}
            << false << false << QString("quiet") << QString("fixed gear: 1700 rpm");
        QTest::newRow("fixed-other-gear") << QJsonObject{{"fixed_gear", true}, {"target_rpm", 2400}}
            << false << false << QString("standard") << QString("fixed gear: 2400 rpm");
        QTest::newRow("fixed-mismatch") << QJsonObject{{"fixed_gear", true}, {"target_rpm", 2000}}
            << false << false << QString() << QString("fixed gear: 2000 rpm");
        QTest::newRow("matching-rpm-without-fixed") << QJsonObject{{"fixed_gear", false}}
            << false << false << QString() << QString("cooling mode not reported as active");
        QTest::newRow("manual") << QJsonObject{{"manual", true}, {"manual_rpm", 1250}}
            << false << true << QString() << QString("Linux manual override: 1250 rpm");
        QTest::newRow("manual-suppresses-fixed") << QJsonObject{{"manual", true},
            {"manual_rpm", 1250}, {"fixed_gear", true}}
            << false << true << QString() << QString("Linux manual override: 1250 rpm");
        QTest::newRow("smart-suppresses-fixed") << QJsonObject{{"smart_mode", true}, {"fixed_gear", true}}
            << true << false << QString() << QString("Smart Speed active");
        QTest::newRow("preset-only") << QJsonObject{{"curve_preset", "performance"}}
            << false << false << QString() << QString("cooling mode not reported as active");
        QTest::newRow("older-status") << QJsonObject{{"manual", false}}
            << false << false << QString() << QString("cooling mode not reported as active");
    }

    void reportedModes()
    {
        QFETCH(QJsonObject, fields);
        QFETCH(bool, smart);
        QFETCH(bool, manual);
        QFETCH(QString, gear);
        QFETCH(QString, status);
        // Seed Smart first: absent fields must clear a previously active highlight.
        report({{"reply", "status"}, {"smart_mode", true}});
        checkUi(true, false, {}, "Smart Speed active");
        fields.insert("reply", "status");
        if (!fields.contains("target_rpm"))
            fields.insert("target_rpm", 1700);
        report(fields);
        checkUi(smart, manual, gear, status);
        QVERIFY(requests.isEmpty());
    }
};

QTEST_MAIN(CoolingUiTest)
#include "cooling_ui_test.moc"
