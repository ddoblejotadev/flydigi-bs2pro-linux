#include <QCommandLineOption>
#include <QCommandLineParser>
#include <QCoreApplication>
#include <QFileInfo>
#include <QApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>

#include <malloc.h>

#include "backend.h"
#include "main.h"

int main(int argc, char *argv[])
{
    // Serve large allocations via mmap so freed blocks return to the OS
    // instead of lingering in glibc arenas (measured ~3 MB PSS on the
    // QML heap; small allocations stay on the fast sbrk path).
    mallopt(M_MMAP_THRESHOLD, 64 * 1024);

    QApplication app(argc, argv);
    QGuiApplication::setApplicationName(QStringLiteral("flydigi-bs2pro-linux"));
#ifdef FLYDIGI_APP_VERSION
    QCoreApplication::setApplicationVersion(QStringLiteral(FLYDIGI_APP_VERSION));
#endif
    QGuiApplication::setApplicationDisplayName(QStringLiteral("Space Station"));
    QGuiApplication::setOrganizationName(QStringLiteral("flydigi-bs2pro-linux"));
    QGuiApplication::setDesktopFileName(QStringLiteral("flydigi-bs2pro-linux"));

    QCommandLineParser parser;
    parser.setApplicationDescription(QStringLiteral("Flydigi BS series cooler dashboard"));
    parser.addHelpOption();
    QCommandLineOption socketOption(
        {QStringLiteral("s"), QStringLiteral("socket")},
        QStringLiteral("Daemon socket (default: $XDG_RUNTIME_DIR/flydigi-bs2pro-linux.sock)"),
        QStringLiteral("path"));
    parser.addOption(socketOption);
    parser.process(app);

    Backend backend;
    if (parser.isSet(socketOption))
        backend.setSocketPath(parser.value(socketOption));
    backend.start();

    ResidentWindow resident;
    QQmlApplicationEngine engine;

    // Qt looks for the QML module next to the binary only in a build tree. An
    // installed copy keeps it under share, so point the engine there.
    const QString appDir = QCoreApplication::applicationDirPath();
    const QStringList importRoots{
        appDir + QStringLiteral("/../share/flydigi-bs2pro-linux/qml"),
        appDir + QStringLiteral("/../lib/flydigi-bs2pro-linux/qml"),
        appDir,
    };
    for (const QString &root : importRoots) {
        if (QFileInfo::exists(root + QStringLiteral("/FlydigiSpace/qmldir")))
            engine.addImportPath(root);
    }

    engine.rootContext()->setContextProperty(QStringLiteral("backend"), &backend);
    engine.rootContext()->setContextProperty(QStringLiteral("resident"), &resident);
    engine.loadFromModule(QStringLiteral("FlydigiSpace"), QStringLiteral("Main"));

    if (engine.rootObjects().isEmpty())
        return 1;

    auto *window = qobject_cast<QWindow *>(engine.rootObjects().first());
    if (!window)
        return 1;
    resident.setWindow(window);

    return app.exec();
}
