#include "backend.h"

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
            QVERIFY2(content > 0, "scroll content has no height");

            auto *gauge = window->findChild<QObject *>(QStringLiteral("rpmModeIndicator"));
            QVERIFY2(gauge && gauge->property("visible").toBool(), "RPM mode indicator is not visible");

            auto *controls = window->findChild<QQuickItem *>(QStringLiteral("coolingControls"));
            QVERIFY2(controls && controls->height() > 0, "cooling controls are not laid out");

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

        window->close();
    }
};

QTEST_MAIN(VisualLayoutTest)
#include "visual_layout_test.moc"
