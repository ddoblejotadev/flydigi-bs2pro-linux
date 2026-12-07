#include "backend.h"

#include <QImage>
#include <QQmlApplicationEngine>
#include <QQmlContext>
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

        const QList<QSize> sizes{{1180, 840}, {1080, 720}, {800, 600}, {560, 420}, {420, 360}};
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
            QVERIFY2(content >= viewport, "scroll content is shorter than the viewport");

            auto *gauge = window->findChild<QObject *>(QStringLiteral("rpmModeIndicator"));
            QVERIFY2(gauge && gauge->property("visible").toBool(), "RPM mode indicator is not visible");

            auto *controls = window->findChild<QObject *>(QStringLiteral("coolingControls"));
            QVERIFY2(controls && controls->property("height").toReal() > 0,
                     "cooling controls are not laid out");

            if (content > viewport) {
                scroll->setProperty("contentY", content - viewport);
                QTRY_VERIFY(scroll->property("contentY").toReal() > 0);
            }
        }

        window->close();
    }
};

QTEST_MAIN(VisualLayoutTest)
#include "visual_layout_test.moc"
