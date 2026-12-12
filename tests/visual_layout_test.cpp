#include "backend.h"

#include <functional>

#include <QImage>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickItem>
#include <QQuickWindow>
#include <QStandardPaths>
#include <QTest>

class VisualLayoutTest : public QObject
{
    Q_OBJECT

private slots:
    void initTestCase()
    {
        QStandardPaths::setTestModeEnabled(true);
    }

    void experimentalLightingSelectorIsVisibleButDisabledWithoutCapability()
    {
        Backend backend;
        QObject resident;
        QQmlApplicationEngine engine;
        engine.addImportPath(QStringLiteral("qrc:/qt/qml"));
        engine.rootContext()->setContextProperty(QStringLiteral("backend"), &backend);
        engine.rootContext()->setContextProperty(QStringLiteral("resident"), &resident);
        engine.loadFromModule(QStringLiteral("FlydigiSpace"), QStringLiteral("Main"));

        QVERIFY2(!engine.rootObjects().isEmpty(), "Main.qml failed to load");
        auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
        QVERIFY(window);
        window->resize(1100, 1400);
        window->show();
        QTest::qWait(100);
        QVERIFY2(window->findChild<QObject *>(QStringLiteral("stripSwitch")),
                 "verified RGB toggle must remain available");
        QVERIFY2(window->findChild<QObject *>(QStringLiteral("stripSwitchLabel")),
                 "RGB on/off label must remain available");
        // Repeater delegates belong to the visual tree, not necessarily the
        // QObject tree (same helper strategy as cooling_ui_test).
        auto *controls = qobject_cast<QQuickItem *>(
            window->findChild<QObject *>(QStringLiteral("coolingControls")));
        QVERIFY(controls);
        QObject *selector = nullptr;
        const std::function<void(QQuickItem *)> walk = [&](QQuickItem *parent) {
            if (selector || !parent)
                return;
            if (parent->objectName() == QStringLiteral("rgbPreset_Rainbow")) {
                selector = parent;
                return;
            }
            for (auto *child : parent->childItems())
                walk(child);
        };
        for (int attempt = 0; attempt < 50 && !selector; ++attempt) {
            walk(controls);
            if (!selector)
                QTest::qWait(100);
        }
        QVERIFY(selector);
        QVERIFY(!selector->property("enabled").toBool());
        // Tap-to-apply: no Send button or confirmation dialog anymore.
        QVERIFY(!window->findChild<QObject *>(QStringLiteral("rgbEffectSend")));
        QVERIFY(!window->findChild<QObject *>(QStringLiteral("rgbEffectConfirmation")));
    }

    void wideLayoutKeepsPresetsVisibleWithoutScrolling()
    {
        Backend backend;
        QObject resident;
        QQmlApplicationEngine engine;
        engine.addImportPath(QStringLiteral("qrc:/qt/qml"));
        engine.rootContext()->setContextProperty(QStringLiteral("backend"), &backend);
        engine.rootContext()->setContextProperty(QStringLiteral("resident"), &resident);
        engine.loadFromModule(QStringLiteral("FlydigiSpace"), QStringLiteral("Main"));

        QVERIFY2(!engine.rootObjects().isEmpty(), "Main.qml failed to load");
        auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
        QVERIFY(window);
        window->resize(1776, 1061);
        window->show();
        QTest::qWait(300);

        auto *controls = qobject_cast<QQuickItem *>(
            window->findChild<QObject *>(QStringLiteral("coolingControls")));
        QVERIFY(controls);
        // Wide windows split the controls card into two columns spanning
        // most of the width, so presets sit inside the viewport.
        QVERIFY(controls->width() > 900);
        QObject *preset = nullptr;
        const std::function<void(QQuickItem *)> walk = [&](QQuickItem *parent) {
            if (preset || !parent)
                return;
            if (parent->objectName() == QStringLiteral("rgbPreset_Rainbow")) {
                preset = parent;
                return;
            }
            for (auto *child : parent->childItems())
                walk(child);
        };
        walk(controls);
        QVERIFY(preset);
        auto *item = qobject_cast<QQuickItem *>(preset);
        const QPointF bottomRight = item->mapToScene(QPointF(item->width(), item->height()));
        QVERIFY(bottomRight.y() <= window->height());

        // Both split cards fill the row height and end aligned: no empty
        // page-background hole under the shorter Lighting column.
        auto *speedCard = window->findChild<QQuickItem *>(QStringLiteral("presetPartSpeed"));
        auto *lightingCard = window->findChild<QQuickItem *>(QStringLiteral("presetPartLighting"));
        QVERIFY(speedCard && lightingCard);
        const qreal speedBottom = speedCard->mapToScene(QPointF(0, speedCard->height())).y();
        const qreal lightingBottom = lightingCard->mapToScene(QPointF(0, lightingCard->height())).y();
        QVERIFY(qAbs(speedBottom - lightingBottom) <= 2);
        QVERIFY(lightingBottom > window->height() - 200);

        // Short windows switch to compact density: same width, lower
        // height, and the scrollable content gets shorter.
        auto *scroll = window->findChild<QObject *>(QStringLiteral("pageScroll"));
        QVERIFY(scroll);
        window->resize(1280, 1100);
        QTest::qWait(250);
        const qreal comfortable = scroll->property("contentHeight").toReal();
        window->resize(1280, 720);
        QTest::qWait(250);
        QVERIFY(scroll->property("contentHeight").toReal() < comfortable);
    }

    void dashboardStaysReachableAtSupportedSizes()
    {
        Backend backend;
        QObject resident;
        QQmlApplicationEngine engine;
        engine.addImportPath(QStringLiteral("qrc:/qt/qml"));
        engine.rootContext()->setContextProperty(QStringLiteral("backend"), &backend);
        engine.rootContext()->setContextProperty(QStringLiteral("resident"), &resident);
        engine.loadFromModule(QStringLiteral("FlydigiSpace"), QStringLiteral("Main"));

        QVERIFY2(!engine.rootObjects().isEmpty(), "Main.qml failed to load");
        auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
        QVERIFY(window);

        window->show();
        QTest::qWait(300);

        bool filledViewportChecked = false;
        const QList<QSize> sizes{{1776, 1071}, {1180, 1400}, {1180, 840}, {1080, 720},
                                 {800, 600}, {560, 420}, {420, 360}};
        for (const QSize &size : sizes) {
            window->resize(size);
            QTest::qWait(250);

            QCOMPARE(window->size(), size);
            QVERIFY2(!window->grabWindow().isNull(), "window did not render");

            auto *scroll = window->findChild<QObject *>(QStringLiteral("pageScroll"));
            QVERIFY2(scroll, "pageScroll is missing");
            const qreal viewport = scroll->property("height").toReal();
            const qreal content = scroll->property("contentHeight").toReal();
            QVERIFY2(viewport > 0, "scroll viewport has no height");
            QVERIFY2(content > 0, "scroll content has no height");

            auto *gauge = window->findChild<QObject *>(QStringLiteral("rpmModeIndicator"));
            QVERIFY2(gauge && gauge->property("visible").toBool(), "RPM mode indicator is not visible");

            auto *controls = window->findChild<QQuickItem *>(QStringLiteral("coolingControls"));
            QVERIFY2(controls && controls->height() > 0, "cooling controls are not laid out");

            auto *body = window->findChild<QObject *>(QStringLiteral("bodyLayout"));
            QVERIFY2(body, "bodyLayout is missing");
            QCOMPARE(body->property("columns").toInt(),
                     size.width() >= 1500 ? 3 : (size.width() >= 980 ? 2 : 1));

            // A page shorter than the viewport must fill it: the footer belongs
            // one 20 px margin above the bottom edge, not right after the cards
            // with a dark, unused band underneath.
            auto *footer = window->findChild<QQuickItem *>(QStringLiteral("curvesFooter"));
            QVERIFY2(footer, "curvesFooter is missing");
            if (content <= viewport + 1) {
                filledViewportChecked = true;
                const qreal footerBottom = footer->mapRectToItem(window->contentItem(),
                        QRectF(0, 0, footer->width(), footer->height())).bottom();
                QVERIFY2(qAbs(footerBottom - (viewport - 20)) <= 1.5,
                         "curvesFooter is not pinned to the bottom margin");
            }

            // Content shorter than the viewport is valid: the page just does not
            // need to scroll. What must always hold is that the last control can
            // be reached, either because it already fits or by scrolling to the end.
            const qreal maxY = qMax<qreal>(0, content - viewport);
            scroll->setProperty("contentY", maxY);
            QTRY_COMPARE(scroll->property("contentY").toReal(), maxY);
            QTRY_VERIFY2(controls->mapRectToItem(window->contentItem(),
                    QRectF(0, 0, controls->width(), controls->height())).bottom()
                    <= window->height() + 1,
                "cooling controls cannot be reached by scrolling");
        }

        QVERIFY2(filledViewportChecked, "no test size exercised the filled-viewport contract");
        window->close();
    }
};

QTEST_MAIN(VisualLayoutTest)
#include "visual_layout_test.moc"
