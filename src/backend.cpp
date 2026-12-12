#include "backend.h"

#include <QColor>
#include <QDebug>
#include <QFile>
#include <QDir>
#include <QSaveFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonValue>
#include <QList>
#include <QPair>
#include <QSet>
#include <QStandardPaths>
#include <QCoreApplication>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QClipboard>
#include <QCryptographicHash>
#include <QDateTime>
#include <QDesktopServices>
#include <QGuiApplication>
#include <QProcess>
#include <QRegularExpression>
#include <QUrl>
#include <algorithm>
#include <cmath>

namespace {

/// Resolve the daemon socket inside the session runtime directory.
QString resolveSocket()
{
    const QString runtime = QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation);
    return (runtime.isEmpty() ? QDir::tempPath() : runtime)
        + QStringLiteral("/flydigi-bs2pro-linux.sock");
}

/// Official per-effect default colors recovered from the service mapper
/// (GetDefaultRgbConfig / InitializeAllEffectConfigs); six LEDs.
const QMap<QString, QVariantList> &officialPresetColorDefaults()
{
    static const QMap<QString, QVariantList> defaults{
        {QStringLiteral("StaticSingle"), {QStringLiteral("#0074FF")}},
        {QStringLiteral("Breathing"), {QStringLiteral("#FFFFFF")}},
        {QStringLiteral("Wave"), {QStringLiteral("#0074FF")}},
        {QStringLiteral("Rainbow"), {QStringLiteral("#FF0000")}},
        {QStringLiteral("Flash"), {QStringLiteral("#FFFFFF")}},
        {QStringLiteral("Streaming"), {QStringLiteral("#FF0000")}},
        {QStringLiteral("StaticMulti"),
         {QStringLiteral("#FF0000"), QStringLiteral("#00FF00"), QStringLiteral("#0000FF")}},
        {QStringLiteral("Rotation"),
         {QStringLiteral("#FF0000"), QStringLiteral("#00FF00"), QStringLiteral("#0000FF")}},
    };
    return defaults;
}

QString presetColorsPath()
{
    return QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation)
        + QStringLiteral("/preset-colors.json");
}

QString guiStatePath()
{
    return QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation)
        + QStringLiteral("/gui-state.json");
}

bool versionGreater(const QString &latest, const QString &current)
{
    auto parts = [](QString text) {
        if (text.startsWith(QLatin1Char('v')))
            text.remove(0, 1);
        QList<int> values;
        for (const QString &segment : text.split(QLatin1Char('.'))) {
            bool ok = false;
            const int value = segment.toInt(&ok);
            values.append(ok ? value : 0);
        }
        return values;
    };
    const QList<int> latestParts = parts(latest);
    const QList<int> currentParts = parts(current);
    const int count = qMax(latestParts.size(), currentParts.size());
    for (int i = 0; i < count; ++i) {
        const int latestValue = i < latestParts.size() ? latestParts.at(i) : 0;
        const int currentValue = i < currentParts.size() ? currentParts.at(i) : 0;
        if (latestValue != currentValue)
            return latestValue > currentValue;
    }
    return false;
}

extern "C" {
    int rename(const char *oldpath, const char *newpath);
    int symlink(const char *target, const char *linkpath);
}

/// Atomically point `linkPath` at `target` (temp symlink + rename).
/// QFile::link creates hard links and QFile::rename refuses existing
/// destinations, so use symlink(2)/rename(2) directly: the stored
/// target stays verbatim (relative to the link's directory) and the
/// rename replaces the old link atomically.
bool replaceSymlink(const QString &target, const QString &linkPath)
{
    const QString tempLink =
        linkPath + QStringLiteral(".tmp-%1").arg(QCoreApplication::applicationPid());
    QFile::remove(tempLink);
    const QByteArray targetBytes = target.toUtf8();
    const QByteArray tempBytes = tempLink.toUtf8();
    const QByteArray linkBytes = linkPath.toUtf8();
    if (::symlink(targetBytes.constData(), tempBytes.constData()) != 0)
        return false;
    return ::rename(tempBytes.constData(), linkBytes.constData()) == 0;
}

bool isKnownPresetEffect(const QString &effect)
{
    static const QSet<QString> known{
        QStringLiteral("StaticSingle"), QStringLiteral("Breathing"), QStringLiteral("Wave"),
        QStringLiteral("Rainbow"), QStringLiteral("Flash"), QStringLiteral("Streaming"),
        QStringLiteral("StaticMulti"), QStringLiteral("Rotation")};
    return known.contains(effect);
}

QList<QColor> parseHexColors(const QVariantList &colors)
{
    QList<QColor> parsed;
    for (const QVariant &entry : colors) {
        const QColor color(entry.toString());
        parsed.append(color.isValid() ? color : QColor(0, 0, 0));
    }
    return parsed;
}

/// Service ConvertFrameColor port for one LED at one animation slot.
QColor presetFrameColor(const QString &effect, const QList<QColor> &colors, int led, int slot)
{
    static const QColor rainbowTable[7] = {
        {255, 0, 0}, {255, 127, 0}, {255, 255, 0}, {0, 255, 0},
        {0, 0, 255}, {75, 0, 130}, {148, 0, 211}};
    static const QColor streamerTable[6] = {
        {0, 0, 255}, {0, 127, 127}, {0, 255, 0}, {127, 127, 0}, {255, 0, 0}, {127, 0, 127}};
    const QColor black(0, 0, 0);
    const QColor first = colors.isEmpty() ? black : colors.first();
    if (effect == QLatin1String("StaticSingle")) {
        return first;
    }
    if (effect == QLatin1String("Breathing")) {
        if (colors.isEmpty() || slot > colors.size() * 2 || slot % 2 == 0)
            return black;
        return colors.at((slot / 2) % colors.size());
    }
    if (effect == QLatin1String("Wave")) {
        const int loopEndPlus1 = 6;
        if (slot >= loopEndPlus1)
            return black;
        const int idx = (slot + led) % loopEndPlus1;
        const int half = qMax(1, loopEndPlus1 / 2);
        const double factor = idx < half ? double(idx) / half
                                         : double(loopEndPlus1 - idx) / half;
        return QColor(qMin(255, int(first.red() * factor)),
                      qMin(255, int(first.green() * factor)),
                      qMin(255, int(first.blue() * factor)));
    }
    if (effect == QLatin1String("Rainbow")) {
        return slot < 7 ? rainbowTable[(slot + led) % 7] : black;
    }
    if (effect == QLatin1String("Flash")) {
        return slot % 2 == 0 ? first : black;
    }
    if (effect == QLatin1String("Streaming")) {
        return slot < 6 ? streamerTable[(slot + led) % 6] : black;
    }
    if (effect == QLatin1String("StaticMulti")) {
        if (slot != 0 || colors.isEmpty())
            return black;
        const int count = qMin(3, int(colors.size()));
        const int i = led % 3;
        return i < count ? colors.at(i) : black;
    }
    if (effect == QLatin1String("Rotation")) {
        if (led >= 6)
            return black;
        for (int i = 0; i < colors.size(); ++i) {
            if ((6 + i - led) % 6 == slot)
                return colors.at(i);
        }
        return black;
    }
    return black;
}

/// The rows worth showing on a dashboard: the package, the disk, the card.
/// Per-core values are noise at a glance and the cooler's own numbers already
/// come with the status.
QString rowName(const QJsonObject &sensor)
{
    const QString hwmon = sensor.value("hwmon").toString();
    const QString label = sensor.value("label").toString();

    if (label == QLatin1String("Package id 0"))
        return QStringLiteral("CPU");
    if ((hwmon == QLatin1String("nvme") || sensor.value("kind").toString() == QLatin1String("nvme")) && label == QLatin1String("Composite"))
        return QStringLiteral("NVMe");
    if (hwmon == QLatin1String("acpitz") || sensor.value("kind").toString() == QLatin1String("chassis"))
        return QStringLiteral("Chassis");
    if (sensor.value("kind").toString() == QLatin1String("gpu"))
        return label.isEmpty() ? QStringLiteral("GPU") : QStringLiteral("GPU ") + label;
    if (label.isEmpty())
        return hwmon;

    return label;
}

int rowRank(const QJsonObject &sensor)
{
    const QString hwmon = sensor.value("hwmon").toString();
    const QString label = sensor.value("label").toString();

    if (label == QLatin1String("Package id 0"))
        return 0;
    if ((hwmon == QLatin1String("nvme") || sensor.value("kind").toString() == QLatin1String("nvme")) && label == QLatin1String("Composite"))
        return 1;
    if (sensor.value("kind").toString() == QLatin1String("gpu"))
        return 2;
    if (hwmon == QLatin1String("acpitz") || sensor.value("kind").toString() == QLatin1String("chassis"))
        return 3;
    if (hwmon == QLatin1String("coretemp") || hwmon == QLatin1String("k10temp"))
        return 100; // a single core, only reached when nothing better exists

    return 4;
}

/// Chips worth a place on the dashboard. A wifi card or a RAM module reports a
/// temperature too, and neither tells anyone anything about the cooler.
bool worthShowing(const QJsonObject &sensor)
{
    const QString hwmon = sensor.value("hwmon").toString();
    const QString label = sensor.value("label").toString();

    if (sensor.value("kind").toString() == QLatin1String("gpu"))
        return true;
    if (sensor.value("kind").toString() == QLatin1String("cpu") && label == QLatin1String("Package id 0"))
        return true;
    if (hwmon == QLatin1String("coretemp") || hwmon == QLatin1String("k10temp"))
        return label == QLatin1String("Package id 0");
    if (hwmon == QLatin1String("nvme") || sensor.value("kind").toString() == QLatin1String("nvme"))
        return label == QLatin1String("Composite");
    if (hwmon == QLatin1String("acpitz") || sensor.value("kind").toString() == QLatin1String("chassis") || sensor.value("kind").toString() == QLatin1String("gpu"))
        return true;

    return false;
}

/// Two identical labels from the same chip are the same reading twice.
QString rowKey(const QJsonObject &sensor)
{
    return sensor.value("hwmon").toString() + QLatin1Char('/')
        + sensor.value("device").toString() + QLatin1Char('/')
        + sensor.value("label").toString();
}

} // namespace

Backend::Backend(QObject *parent)
    : QObject(parent)
{
    {
        QFile file(presetColorsPath());
        if (file.open(QIODevice::ReadOnly)) {
            const QJsonObject root = QJsonDocument::fromJson(file.readAll()).object();
            for (auto it = root.begin(); it != root.end(); ++it) {
                QVariantMap entry;
                if (it.value().isArray()) {
                    QVariantList colors;
                    for (const QJsonValue &color : it.value().toArray())
                        colors.append(color.toString());
                    entry.insert(QStringLiteral("colors"), colors);
                } else if (it.value().isObject()) {
                    const QJsonObject object = it.value().toObject();
                    QVariantList colors;
                    for (const QJsonValue &color : object.value(QStringLiteral("colors")).toArray())
                        colors.append(color.toString());
                    entry.insert(QStringLiteral("colors"), colors);
                    entry.insert(QStringLiteral("name"),
                                 object.value(QStringLiteral("name")).toString());
                    entry.insert(QStringLiteral("speed"),
                                 object.value(QStringLiteral("speed")).toInt(95));
                }
                if (!entry.value(QStringLiteral("colors")).toList().isEmpty())
                    m_presetColorOverrides.insert(it.key(), entry);
            }
        }
    }
    {
        QFile file(guiStatePath());
        if (file.open(QIODevice::ReadOnly)) {
            const QJsonObject state = QJsonDocument::fromJson(file.readAll()).object();
            const QString mode = state.value(QStringLiteral("lightMode")).toString();
            if (mode == QLatin1String("static") || mode == QLatin1String("effect"))
                m_lightMode = mode;
            const int speed = state.value(QStringLiteral("speed")).toInt();
            if (speed >= 1 && speed <= 100)
                m_rgbEffectSpeed = speed;
            const QString effect = state.value(QStringLiteral("presetEffect")).toString();
            if (isKnownPresetEffect(effect))
                m_presetEffect = effect;
            m_dismissedVersion = state.value(QStringLiteral("updateDismissedVersion")).toString();
            m_lastCheckEpoch = state.value(QStringLiteral("updateLastCheck")).toVariant().toLongLong();
            m_updateEtag = state.value(QStringLiteral("updateEtag")).toString();
        }
    }
    m_reconnect.setInterval(1000);
    m_reconnect.setSingleShot(false);
    connect(&m_reconnect, &QTimer::timeout, this, &Backend::tryConnect);

    m_statusTimer.setInterval(1000);
    m_statusTimer.setSingleShot(false);
    connect(&m_statusTimer, &QTimer::timeout, this, [this] {
        if (m_command.state() == QLocalSocket::ConnectedState)
            send(QJsonObject{{QStringLiteral("request"), QStringLiteral("status")} });
    });

    m_lightTimer.setInterval(140);
    m_lightTimer.setSingleShot(true);
    connect(&m_lightTimer, &QTimer::timeout, this, &Backend::sendLighting);

    m_updateTimer.setInterval(30 * 60 * 1000);
    connect(&m_updateTimer, &QTimer::timeout, this, &Backend::maybeCheckForUpdates);

    connect(&m_command, &QLocalSocket::connected, this, [this] {
        m_problem.clear();
        QJsonArray pending;
        emit changed();
        refreshAll();
    });

    connect(&m_stream, &QLocalSocket::connected, this, [this] {
        m_stream.write(QByteArrayLiteral("{\"request\":\"subscribe\"}\n"));
        m_stream.flush();
        m_connected = true;
        emit changed();
    });

    connect(&m_command, &QLocalSocket::disconnected, this, [this] {
        m_connected = false;
        m_experimentalRgbEffects = false;
        emit changed();
    });
    connect(&m_stream, &QLocalSocket::disconnected, this, [this] {
        m_connected = false;
        m_experimentalRgbEffects = false;
        emit changed();
    });

    connect(&m_command, &QLocalSocket::readyRead, this, [this] {
        readLines(&m_command, m_commandBuffer);
    });
    connect(&m_stream, &QLocalSocket::readyRead, this, [this] {
        readLines(&m_stream, m_streamBuffer);
    });

    connect(&m_command, &QLocalSocket::errorOccurred, this, [this](QLocalSocket::LocalSocketError) {
        m_connected = false;
        m_experimentalRgbEffects = false;
        emit changed();
    });
    connect(&m_stream, &QLocalSocket::errorOccurred, this, [this](QLocalSocket::LocalSocketError) {
        m_connected = false;
        m_experimentalRgbEffects = false;
        emit changed();
    });
}

void Backend::setSocketPath(const QString &path)
{
    m_socketPath = path;
    emit changed();
}

void Backend::start()
{
    if (m_socketPath.isEmpty())
        m_socketPath = resolveSocket();

    tryConnect();
    m_reconnect.start();
    m_statusTimer.start();
    m_updateTimer.start();
    maybeCheckForUpdates();
}

bool Backend::isVersionNewer(const QString &latest, const QString &current) const
{
    return versionGreater(latest, current);
}

bool Backend::shouldOfferUpdate(const QString &latest) const
{
    const QString stripped = latest.startsWith(QLatin1Char('v')) ? latest.mid(1) : latest;
    return isVersionNewer(stripped, QCoreApplication::applicationVersion())
        && stripped != m_dismissedVersion;
}

bool Backend::updateDue() const
{
    if (m_lastCheckEpoch <= 0)
        return true;
    return QDateTime::currentSecsSinceEpoch() - m_lastCheckEpoch >= 24 * 60 * 60;
}

void Backend::maybeCheckForUpdates()
{
    if (updateDue())
        checkForUpdates();
}

QString Backend::updateInstallRoot() const
{
    const QString override = qEnvironmentVariable("FLYDIGI_INSTALL_ROOT");
    if (!override.isEmpty())
        return override;
    return QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation)
        + QStringLiteral("/flydigi-bs2pro-linux");
}

bool Backend::canInstallUpdate() const
{
    if (qEnvironmentVariableIsSet("FLYDIGI_ALLOW_DEV_UPDATE"))
        return true;
    const QString root = updateInstallRoot();
    const QFileInfo currentInfo(root + QStringLiteral("/current"));
    if (!currentInfo.isSymLink() || currentInfo.canonicalFilePath().isEmpty())
        return false;
    // Only an installed build may replace itself: the running binary
    // must live under the install root's versions/ (or an AppImage
    // mount, where APPDIR points at the extracted tree).
    const QString appPath = QCoreApplication::applicationFilePath();
    return currentInfo.canonicalFilePath().startsWith(root + QStringLiteral("/versions/"))
        && (appPath.startsWith(root + QStringLiteral("/versions/"))
            || qEnvironmentVariableIsSet("APPDIR"));
}

void Backend::checkForUpdates()
{
    if (m_updateReply)
        return;
    const bool apiOverridden = !qEnvironmentVariable("FLYDIGI_UPDATE_API_URL").isEmpty();
    if (qEnvironmentVariableIsSet("FLYDIGI_DISABLE_UPDATE_CHECK")
        || (QStandardPaths::isTestModeEnabled() && !apiOverridden))
        return;
    const QString apiUrl = apiOverridden
        ? qEnvironmentVariable("FLYDIGI_UPDATE_API_URL")
        : QStringLiteral("https://api.github.com/repos/ddoblejotadev/flydigi-bs2pro-linux/releases/latest");
    QNetworkRequest request{apiUrl};
    request.setHeader(QNetworkRequest::UserAgentHeader,
                      QStringLiteral("flydigi-bs2pro-linux/%1")
                          .arg(QCoreApplication::applicationVersion()));
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::NoLessSafeRedirectPolicy);
    if (!m_updateEtag.isEmpty())
        request.setRawHeader("If-None-Match", m_updateEtag.toUtf8());
    m_updateReply = m_network.get(request);
    connect(m_updateReply, &QNetworkReply::finished, this, &Backend::onUpdateReplyFinished);
}

void Backend::finishUpdateCheck(const QString &tag, const QString &notes,
                                const QString &assetUrl, const QString &sumsUrl,
                                const QString &assetName, const QString &htmlUrl,
                                const QString &etag)
{
    m_lastCheckEpoch = QDateTime::currentSecsSinceEpoch();
    if (!etag.isEmpty())
        m_updateEtag = etag;
    saveGuiState();
    if (!shouldOfferUpdate(tag))
        return;
    m_latestVersion = tag.startsWith(QLatin1Char('v')) ? tag.mid(1) : tag;
    m_releaseNotes = notes;
    m_assetUrl = assetUrl;
    m_sumsUrl = sumsUrl;
    m_assetName = assetName;
    m_releaseUrl = htmlUrl;
    m_updateAvailable = true;
    emit changed();
}

void Backend::resolveLatestTagFallback()
{
    // The GitHub API rate-limits shared IPs; the release page redirect
    // is not API-rate-limited and resolves the latest tag directly.
    QNetworkRequest request{
        QStringLiteral("https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/latest")};
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::ManualRedirectPolicy);
    auto *reply = m_network.get(request);
    connect(reply, &QNetworkReply::finished, this, [this, reply] {
        reply->deleteLater();
        const QUrl location =
            reply->attribute(QNetworkRequest::RedirectionTargetAttribute).toUrl();
        const QString tag = location.path().section(QLatin1Char('/'), -1);
        if (tag.isEmpty()) {
            qInfo().noquote() << "Update check failed: could not resolve the latest tag";
            return;
        }
        const QString version = tag.startsWith(QLatin1Char('v')) ? tag.mid(1) : tag;
        const QString assetName =
            QStringLiteral("flydigi-bs2pro-linux-%1-x86_64.AppImage").arg(version);
        const QString base = QStringLiteral(
                                 "https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/download/")
            + tag;
        finishUpdateCheck(tag, QString(), base + QLatin1Char('/') + assetName,
                          base + QStringLiteral("/flydigi-bs2pro-linux-%1-SHA256SUMS").arg(version),
                          assetName, location.toString(), QString());
    });
}

void Backend::onUpdateReplyFinished()
{
    auto *reply = m_updateReply;
    m_updateReply = nullptr;
    if (!reply)
        return;
    const int statusCode = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
    const QString etag = QString::fromUtf8(reply->rawHeader("ETag"));
    if (statusCode == 304) {
        reply->deleteLater();
        m_lastCheckEpoch = QDateTime::currentSecsSinceEpoch();
        saveGuiState();
        return;
    }
    if (reply->error() != QNetworkReply::NoError || statusCode / 100 != 2) {
        qInfo().noquote() << "Update check failed:" << reply->errorString();
        reply->deleteLater();
        resolveLatestTagFallback();
        return;
    }
    const QByteArray body = reply->readAll();
    reply->deleteLater();
    QJsonParseError error{};
    const QJsonDocument document = QJsonDocument::fromJson(body, &error);
    if (error.error != QJsonParseError::NoError || !document.isObject()) {
        resolveLatestTagFallback();
        return;
    }
    const QJsonObject release = document.object();
    QString assetUrl;
    QString sumsUrl;
    QString assetName;
    for (const QJsonValue &assetValue : release.value(QStringLiteral("assets")).toArray()) {
        const QJsonObject asset = assetValue.toObject();
        const QString name = asset.value(QStringLiteral("name")).toString();
        if (name.endsWith(QStringLiteral("x86_64.AppImage"))) {
            assetName = name;
            assetUrl = asset.value(QStringLiteral("browser_download_url")).toString();
        } else if (name.endsWith(QStringLiteral("SHA256SUMS"))) {
            sumsUrl = asset.value(QStringLiteral("browser_download_url")).toString();
        }
    }
    finishUpdateCheck(release.value(QStringLiteral("tag_name")).toString(),
                      release.value(QStringLiteral("body")).toString(), assetUrl, sumsUrl,
                      assetName, release.value(QStringLiteral("html_url")).toString(), etag);
}

void Backend::setUpdateState(const QString &state)
{
    m_updateState = state;
    emit changed();
}

void Backend::failUpdate(const QString &message)
{
    m_updateError = message;
    setUpdateState(QStringLiteral("error"));
}

void Backend::startUpdateDownload()
{
    if (m_sumsReply || m_downloadReply || m_updateState == QStringLiteral("downloading"))
        return;
    if (!canInstallUpdate()) {
        failUpdate(QStringLiteral(
            "In-app install is only available for installed builds. Use the installer command instead."));
        return;
    }
    if (m_assetUrl.isEmpty() || m_sumsUrl.isEmpty() || m_assetName.isEmpty()) {
        failUpdate(QStringLiteral(
            "Release assets are unavailable. Open the release page for details."));
        return;
    }
    m_updateError.clear();
    m_updateCancelled = false;
    m_expectedSha256.clear();
    m_updateProgress = 0;
    setUpdateState(QStringLiteral("downloading"));
    QNetworkRequest request{QUrl(m_sumsUrl)};
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::NoLessSafeRedirectPolicy);
    m_sumsReply = m_network.get(request);
    connect(m_sumsReply, &QNetworkReply::finished, this, &Backend::onSumsFinished);
}

void Backend::cancelUpdateDownload()
{
    m_updateCancelled = true;
    if (m_sumsReply)
        m_sumsReply->abort();
    if (m_downloadReply)
        m_downloadReply->abort();
    if (!m_sumsReply && !m_downloadReply)
        setUpdateState(QStringLiteral("idle"));
}

void Backend::dismissUpdate()
{
    m_dismissedVersion = m_latestVersion;
    m_updateAvailable = false;
    saveGuiState();
    emit changed();
}

void Backend::openReleasePage()
{
    if (!m_releaseUrl.isEmpty())
        QDesktopServices::openUrl(QUrl(m_releaseUrl));
}

void Backend::copyInstallerCommand()
{
    QGuiApplication::clipboard()->setText(QStringLiteral(
        "mkdir -p ~/.local/bin && curl --fail --location --output ~/.local/bin/flydigi-installer https://github.com/ddoblejotadev/flydigi-bs2pro-linux/releases/latest/download/flydigi-installer && chmod +x ~/.local/bin/flydigi-installer && ~/.local/bin/flydigi-installer"));
}

void Backend::relaunchAfterUpdate()
{
    const QString appImage =
        QFileInfo(updateInstallRoot() + QStringLiteral("/current")).canonicalFilePath();
    if (appImage.isEmpty()) {
        failUpdate(QStringLiteral("Updated AppImage not found for restart."));
        return;
    }
    QStringList forward;
    const QStringList args = QCoreApplication::arguments();
    for (int i = 1; i < args.size(); ++i) {
        if ((args.at(i) == QStringLiteral("--socket") || args.at(i) == QStringLiteral("-s"))
            && i + 1 < args.size())
            forward << args.at(i) << args.at(++i);
    }
    if (!QProcess::startDetached(appImage, forward)) {
        failUpdate(QStringLiteral(
            "Could not restart the app. Please relaunch Space Station manually."));
        return;
    }
    QCoreApplication::quit();
}

void Backend::onSumsFinished()
{
    auto *reply = m_sumsReply;
    m_sumsReply = nullptr;
    if (!reply)
        return;
    const QByteArray body = reply->readAll();
    const bool failed = reply->error() != QNetworkReply::NoError;
    reply->deleteLater();
    if (m_updateCancelled) {
        setUpdateState(QStringLiteral("idle"));
        return;
    }
    if (failed) {
        failUpdate(QStringLiteral("Could not download the release checksums."));
        return;
    }
    for (const QString &line : QString::fromUtf8(body).split(QLatin1Char('\n'))) {
        const QStringList fields = line.trimmed().split(QRegularExpression(QStringLiteral("\\s+")));
        if (fields.size() == 2 && fields.at(1) == m_assetName) {
            m_expectedSha256 = fields.at(0).toLower();
            break;
        }
    }
    if (m_expectedSha256.size() != 64) {
        failUpdate(QStringLiteral("Release checksums did not include the AppImage."));
        return;
    }
    const QString dir = updateInstallRoot() + QStringLiteral("/versions/") + m_latestVersion;
    QDir().mkpath(dir);
    const QString partPath = dir + QStringLiteral("/.") + m_assetName + QStringLiteral(".part");
    QFile::remove(partPath);
    m_downloadFile = std::make_unique<QFile>(partPath);
    if (!m_downloadFile->open(QIODevice::WriteOnly)) {
        m_downloadFile.reset();
        failUpdate(QStringLiteral("Could not create the download file."));
        return;
    }
    QNetworkRequest request{QUrl(m_assetUrl)};
    request.setAttribute(QNetworkRequest::RedirectPolicyAttribute,
                         QNetworkRequest::NoLessSafeRedirectPolicy);
    m_downloadReply = m_network.get(request);
    connect(m_downloadReply, &QNetworkReply::readyRead, this, [this] {
        if (m_downloadReply && m_downloadFile)
            m_downloadFile->write(m_downloadReply->readAll());
    });
    connect(m_downloadReply, &QNetworkReply::downloadProgress, this,
            [this](qint64 received, qint64 total) {
                if (total > 0) {
                    m_updateProgress = static_cast<int>(received * 100 / total);
                    emit changed();
                }
            });
    connect(m_downloadReply, &QNetworkReply::finished, this, &Backend::onDownloadFinished);
}

void Backend::onDownloadFinished()
{
    auto *reply = m_downloadReply;
    m_downloadReply = nullptr;
    if (!reply)
        return;
    if (m_downloadFile && reply->isOpen())
        m_downloadFile->write(reply->readAll());
    const bool failed = reply->error() != QNetworkReply::NoError;
    const QString errorText = reply->errorString();
    reply->deleteLater();
    const QString dir = updateInstallRoot() + QStringLiteral("/versions/") + m_latestVersion;
    const QString partPath = dir + QStringLiteral("/.") + m_assetName + QStringLiteral(".part");
    if (m_downloadFile)
        m_downloadFile->close();
    if (m_updateCancelled) {
        if (m_downloadFile) {
            m_downloadFile->remove();
            m_downloadFile.reset();
        }
        setUpdateState(QStringLiteral("idle"));
        return;
    }
    if (failed) {
        if (m_downloadFile) {
            m_downloadFile->remove();
            m_downloadFile.reset();
        }
        failUpdate(QStringLiteral("Download failed: %1").arg(errorText));
        return;
    }
    setUpdateState(QStringLiteral("verifying"));
    QFile file(partPath);
    if (!file.open(QIODevice::ReadOnly)) {
        failUpdate(QStringLiteral("Could not read the downloaded file."));
        return;
    }
    QCryptographicHash hash(QCryptographicHash::Sha256);
    hash.addData(&file);
    file.close();
    if (QString::fromLatin1(hash.result().toHex()).toLower() != m_expectedSha256) {
        QFile::remove(partPath);
        m_downloadFile.reset();
        failUpdate(QStringLiteral("Checksum mismatch — the download was discarded."));
        return;
    }
    setUpdateState(QStringLiteral("installing"));
    m_downloadFile.reset();
    const QString finalPath = dir + QLatin1Char('/') + m_assetName;
    QFile::remove(finalPath);
    if (!QFile::rename(partPath, finalPath)) {
        failUpdate(QStringLiteral("Could not install the downloaded file."));
        return;
    }
    QFileDevice::Permissions permissions = QFileInfo(finalPath).permissions();
    permissions |= QFileDevice::ExeOwner | QFileDevice::ExeUser | QFileDevice::ExeGroup
        | QFileDevice::ExeOther;
    QFile(finalPath).setPermissions(permissions);
    const QString root = updateInstallRoot();
    const QString currentPath = root + QStringLiteral("/current");
    const QString oldTarget = QFileInfo(currentPath).symLinkTarget();
    if (!oldTarget.isEmpty()) {
        const QString oldAbsolute = oldTarget.startsWith(QLatin1Char('/'))
            ? oldTarget
            : root + QLatin1Char('/') + oldTarget;
        replaceSymlink(QDir(root).relativeFilePath(QDir::cleanPath(oldAbsolute)),
                       root + QStringLiteral("/previous"));
    }
    if (!replaceSymlink(QStringLiteral("versions/%1/%2").arg(m_latestVersion, m_assetName),
                         currentPath)) {
        failUpdate(QStringLiteral("Could not switch the current version."));
        return;
    }
    m_updateInstalled = true;
    m_updateProgress = 100;
    setUpdateState(QStringLiteral("done"));
}

void Backend::tryConnect()
{
    if (m_socketPath.isEmpty())
        m_socketPath = resolveSocket();

    if (m_command.state() == QLocalSocket::UnconnectedState)
        m_command.connectToServer(m_socketPath);
    if (m_stream.state() == QLocalSocket::UnconnectedState)
        m_stream.connectToServer(m_socketPath);
}

void Backend::refreshAll()
{
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("status")}});
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("sensors")}});
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("gears")}});
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("get_config")}});
}

void Backend::send(const QJsonObject &request)
{
    if (m_command.state() != QLocalSocket::ConnectedState) {
        // The daemon is not there yet; the reconnect timer will bring it back
        // and refreshAll runs again on connect.
        return;
    }

    m_command.write(QJsonDocument(request).toJson(QJsonDocument::Compact) + '\n');
    m_command.flush();
    qInfo().noquote() << "->" << QString::fromUtf8(QJsonDocument(request).toJson(QJsonDocument::Compact));
}

void Backend::holdSpeed(int rpm)
{
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_manual")},
                 {QStringLiteral("rpm"), rpm}});
}

void Backend::releaseManual()
{
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_manual")},
                 {QStringLiteral("rpm"), QJsonValue()}});
}

/// Explicitly request Smart Speed; status confirms the resulting mode.
void Backend::setAutomatic()
{
    if (m_smartMode)
        return;
    m_smartMode = true;
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_automatic")} });
}

/// Rewrite one of the four speeds stored in the cooler.
void Backend::writeGear(const QString &name, int rpm)
{
    // Map UI gear names to daemon gear names
    static const QMap<QString, QString> gearAlias = {
        {"Silent", QStringLiteral("quiet")},
        {"Standard", QStringLiteral("standard")},
        {"Strong", QStringLiteral("strong")},
        {"Overclock", QStringLiteral("overclock")}
    };
    QString gearName = gearAlias.value(name, name);

    // Map UI RPM arrays to daemon gear names' expected RPM levels
    static const QMap<QString, QVector<int>> officialGears = {
        {"quiet", {1300, 1700, 1900}},
        {"standard", {2100, 2400, 2700}},
        {"strong", {2800, 3000, 3300}},
        {"overclock", {3500, 3700, 4000}}
    };

    if (!officialGears.contains(gearName)) {
        qWarning() << "Unknown gear" << gearName;
        return;
    }
    const auto &levels = officialGears[gearName];
    // Find closest RPM level or clamp to max
    int target = std::find(levels.begin(), levels.end(), rpm) != levels.end() ? rpm :
                   (rpm < levels.first() ? levels.first() : levels.last());
    // Supply gating: clamp to supply_max_rpm from daemon status
    int clamped = qBound(500, target, m_supplyMaxRpm);
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_gear")},
                 {QStringLiteral("gear"), gearName},
                 {QStringLiteral("rpm"), clamped}});
}

void Backend::setStandby(const QString &mode)
{
    if (mode == m_standby)
        return;

    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_standby")},
                 {QStringLiteral("standby"), mode}});
    m_standby = mode;
    emit changed();
}

void Backend::setStrip(bool on)
{
    setLightMode(on ? QStringLiteral("static") : QStringLiteral("off"));
}

void Backend::setLightMode(const QString &mode)
{
    if (mode != QLatin1String("off") && mode != QLatin1String("static")
        && mode != QLatin1String("effect"))
        return;

    if (mode == m_lightMode)
        return;

    m_lightMode = mode;
    pushLighting();
}

void Backend::setLightColor(const QString &color)
{
    const QColor parsed(color);
    if (!parsed.isValid())
        return;

    m_lightColor = color.toUpper();
    m_lightMode = QStringLiteral("static");
    pushLighting();
}

QStringList Backend::lightColors() const
{
    // Keep the legacy QColor input forms while exposing canonical RGB entries.
    return {QColor(m_lightColor).name(QColor::HexRgb).toUpper()};
}

bool Backend::setLightColors(const QStringList &colors)
{
    // Never silently truncate a sequence the daemon cannot represent.
    if (colors.size() != lightColorLimit())
        return false;

    const QString &color = colors.first();
    if (color.size() != 7 || !color.startsWith(QLatin1Char('#')) || !QColor(color).isValid())
        return false;

    setLightColor(color);
    return true;
}

void Backend::setLightEffect(int effect)
{
    m_lightEffect = qBound(1, effect, 5);
    m_lightMode = QStringLiteral("effect");
    pushLighting();
}

QVariantList Backend::presetColorList(const QString &effect) const
{
    const auto it = m_presetColorOverrides.find(effect);
    if (it != m_presetColorOverrides.end())
        return it.value().toMap().value(QStringLiteral("colors")).toList();
    const auto defaults = officialPresetColorDefaults().find(effect);
    return defaults != officialPresetColorDefaults().end()
        ? defaults.value()
        : QVariantList{QStringLiteral("#FFFFFF")};
}

bool Backend::hasPresetColorOverride(const QString &effect) const
{
    return m_presetColorOverrides.contains(effect);
}

QString Backend::presetCustomName(const QString &effect) const
{
    const auto it = m_presetColorOverrides.find(effect);
    return it == m_presetColorOverrides.end()
        ? QString()
        : it.value().toMap().value(QStringLiteral("name")).toString();
}

int Backend::presetSpeedFor(const QString &effect) const
{
    const auto it = m_presetColorOverrides.find(effect);
    if (it == m_presetColorOverrides.end())
        return m_rgbEffectSpeed;
    const int stored = it.value().toMap().value(QStringLiteral("speed")).toInt();
    return qBound(1, stored == 0 ? 95 : stored, 100);
}

namespace {
void savePresetColorOverrides(const QVariantMap &overrides)
{
    QDir().mkpath(QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation));
    QJsonObject root;
    for (auto it = overrides.begin(); it != overrides.end(); ++it) {
        const QVariantMap entry = it.value().toMap();
        QJsonArray array;
        for (const QVariant &color : entry.value(QStringLiteral("colors")).toList())
            array.append(color.toString());
        root[it.key()] = QJsonObject{{QStringLiteral("colors"), array},
                                     {QStringLiteral("name"), entry.value(QStringLiteral("name")).toString()},
                                     {QStringLiteral("speed"),
                                      entry.value(QStringLiteral("speed")).toInt() == 0
                                          ? 95
                                          : entry.value(QStringLiteral("speed")).toInt()}};
    }
    QFile file(presetColorsPath());
    if (file.open(QIODevice::WriteOnly | QIODevice::Truncate))
        file.write(QJsonDocument(root).toJson());
}
} // namespace

void Backend::setPresetColors(const QString &effect, const QVariantList &colors,
                              const QString &name, int speedPct)
{
    QVariantList normalized;
    for (const QVariant &entry : colors) {
        const QColor color(entry.toString());
        if (color.isValid())
            normalized.append(color.name(QColor::HexRgb).toUpper());
        if (normalized.size() >= 6)
            break;
    }
    if (normalized.isEmpty()) {
        resetPresetColors(effect);
        return;
    }
    QVariantMap entry;
    entry.insert(QStringLiteral("colors"), normalized);
    entry.insert(QStringLiteral("name"), name.trimmed());
    entry.insert(QStringLiteral("speed"), qBound(1, speedPct, 100));
    m_presetColorOverrides.insert(effect, entry);
    savePresetColorOverrides(m_presetColorOverrides);
    ++m_presetOverridesVersion;
    emit changed();
}

void Backend::resetPresetColors(const QString &effect)
{
    if (m_presetColorOverrides.remove(effect) == 0)
        return;
    savePresetColorOverrides(m_presetColorOverrides);
    ++m_presetOverridesVersion;
    emit changed();
}

QVariantList Backend::presetPreviewFrame(const QString &effect, const QVariantList &colors,
                                         int slot) const
{
    const QList<QColor> parsed = parseHexColors(colors);
    QVariantList frame;
    for (int led = 0; led < 6; ++led)
        frame.append(presetFrameColor(effect, parsed, led, slot)
                         .name(QColor::HexRgb)
                         .toUpper());
    return frame;
}

void Backend::setRgbEffectSpeed(int percent)
{
    const int clamped = qBound(1, percent, 100);
    if (clamped == m_rgbEffectSpeed)
        return;
    m_rgbEffectSpeed = clamped;
    saveGuiState();
    emit changed();
}

void Backend::setPresetEffect(const QString &effect)
{
    if (!isKnownPresetEffect(effect) || effect == m_presetEffect)
        return;
    m_presetEffect = effect;
    saveGuiState();
    emit changed();
}

void Backend::saveGuiState() const
{
    QDir().mkpath(QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation));
    QJsonObject state{{QStringLiteral("lightMode"), m_lightMode},
                      {QStringLiteral("speed"), m_rgbEffectSpeed},
                      {QStringLiteral("presetEffect"), m_presetEffect}};
    if (!m_dismissedVersion.isEmpty())
        state.insert(QStringLiteral("updateDismissedVersion"), m_dismissedVersion);
    if (m_lastCheckEpoch > 0)
        state.insert(QStringLiteral("updateLastCheck"), m_lastCheckEpoch);
    if (!m_updateEtag.isEmpty())
        state.insert(QStringLiteral("updateEtag"), m_updateEtag);
    QFile file(guiStatePath());
    if (file.open(QIODevice::WriteOnly | QIODevice::Truncate))
        file.write(QJsonDocument(state).toJson());
}

bool Backend::sendExperimentalRgbEffect(const QString &effect)
{
    static const QSet<QString> effects{
        QStringLiteral("StaticSingle"), QStringLiteral("Breathing"), QStringLiteral("Wave"),
        QStringLiteral("Rainbow"), QStringLiteral("Flash"), QStringLiteral("Streaming"),
        QStringLiteral("StaticMulti"), QStringLiteral("Rotation")};
    if (!m_connected || !m_experimentalRgbEffects || !effects.contains(effect)
        || m_command.state() != QLocalSocket::ConnectedState)
        return false;
    // The slider is a percent (100 = fastest). Firmware LoopTime acts as
    // frame delay (official defaults sit at proto speed 30-50), so map
    // percent inversely to the proto speed the daemon converts /10. A
    // saved per-preset speed wins over the global slider.
    const int protoSpeed = (101 - presetSpeedFor(effect)) * 10;
    m_lightMode = QStringLiteral("effect");
    saveGuiState();
    QJsonObject lighting{
        {QStringLiteral("mode"), QJsonObject{{QStringLiteral("mode"), QStringLiteral("effect")}}},
        {QStringLiteral("effect"), effect},
        {QStringLiteral("speed"), protoSpeed}};
    const auto overrideIt = m_presetColorOverrides.find(effect);
    if (overrideIt != m_presetColorOverrides.end()) {
        QJsonArray colors;
        for (const QVariant &entry :
             overrideIt.value().toMap().value(QStringLiteral("colors")).toList()) {
            const QColor color(entry.toString());
            if (!color.isValid())
                continue;
            colors.append(QJsonObject{{QStringLiteral("r"), color.red()},
                                      {QStringLiteral("g"), color.green()},
                                      {QStringLiteral("b"), color.blue()}});
        }
        if (!colors.isEmpty())
            lighting.insert(QStringLiteral("colors"), colors);
    }
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_lighting")},
        {QStringLiteral("lighting"), lighting},
        {QStringLiteral("experimental"), true}});
    return true;
}

void Backend::setLightBrightness(int percent)
{
    const int clamped = qBound(0, percent, 100);
    if (clamped == m_lightBrightness)
        return;

    m_lightBrightness = clamped;
    pushLighting();
}

void Backend::setLightSpeed(int speed)
{
    const int clamped = qBound(10, speed, 2550);
    if (clamped == m_lightSpeed)
        return;

    m_lightSpeed = clamped;
    pushLighting();
}

void Backend::setLightIndicators(bool on)
{
    if (on == m_lightIndicators)
        return;

    m_lightIndicators = on;
    pushLighting();
}

void Backend::pushLighting()
{
    saveGuiState();
    emit changed();
    m_lightTimer.start();
}

void Backend::sendLighting()
{
    // LightMode is an internally tagged enum *inside* a Lighting struct, so the
    // wire shape nests one level deeper than it looks: the mode object carries
    // its own "mode" tag. Flattening it makes the daemon reject the request.
    QJsonObject mode;
    if (m_lightMode == QLatin1String("off")) {
        mode.insert(QStringLiteral("mode"), QStringLiteral("off"));
    } else if (m_lightMode == QLatin1String("static")) {
        const QColor color(m_lightColor);
        mode.insert(QStringLiteral("mode"), QStringLiteral("static"));
        mode.insert(QStringLiteral("color"),
                    QJsonObject{{QStringLiteral("r"), color.red()},
                                {QStringLiteral("g"), color.green()},
                                {QStringLiteral("b"), color.blue()}});
    } else if (m_lightMode == QLatin1String("effect")) {
        mode.insert(QStringLiteral("mode"), QStringLiteral("effect"));
        mode.insert(QStringLiteral("effect"), m_lightEffect);
    } else {
        mode.insert(QStringLiteral("mode"), QStringLiteral("off"));
    }

    QJsonObject lighting;
    lighting.insert(QStringLiteral("mode"), mode);
    lighting.insert(QStringLiteral("brightness"), m_lightBrightness);
    lighting.insert(QStringLiteral("indicators"), m_lightIndicators);
    if (m_lightMode == QLatin1String("effect")) {
        QJsonArray colors;
        const QColor color(m_lightColor);
        colors.append(QJsonObject{{QStringLiteral("r"), color.red()},
                                  {QStringLiteral("g"), color.green()},
                                  {QStringLiteral("b"), color.blue()}});
        lighting.insert(QStringLiteral("colors"), colors);
        lighting.insert(QStringLiteral("speed"), m_lightSpeed);
        lighting.insert(QStringLiteral("ledCount"), 6);
    }

    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_lighting")},
                 {QStringLiteral("lighting"), lighting}});
}

void Backend::readLines(QLocalSocket *socket, QByteArray &buffer)
{
    Q_UNUSED(socket)
    buffer.append(socket->readAll());

    qsizetype newline;
    while ((newline = buffer.indexOf('\n')) >= 0) {
        const QByteArray line = buffer.left(newline).trimmed();
        buffer.remove(0, newline + 1);
        if (!line.isEmpty())
            dispatch(line);
    }
}

void Backend::dispatch(const QByteArray &line)
{
    QJsonParseError error{};
    const QJsonDocument document = QJsonDocument::fromJson(line, &error);
    if (error.error != QJsonParseError::NoError || !document.isObject())
        return;

    const QJsonObject object = document.object();
    const QString reply = object.value(QStringLiteral("reply")).toString();

    if (reply == QLatin1String("status"))
        applyStatus(object);
    else if (reply == QLatin1String("sensors"))
        applySensors(object);
    else if (reply == QLatin1String("gears"))
        applyGears(object);
    else if (reply == QLatin1String("config"))
        applyConfig(object);
    else if (reply == QLatin1String("ok")) {
        const QJsonValue status = object.value(QStringLiteral("status"));
        if (status.isObject())
            applyStatus(status.toObject());
        // Mutation readback is authoritative, then refresh both persistent
        // snapshots and gear metadata so the visual state never waits for the
        // next user click.
        refreshAll();
    } else if (reply == QLatin1String("error")) {
        const QString message = object.value(QStringLiteral("message")).toString();
        // An RGB upload refused with cooling confirmed intact is a
        // transient device-busy refusal, not a problem: the fan mode is
        // untouched and the next tap applies. Keep the red banner for
        // real errors only.
        if (message.contains(QStringLiteral("cooling mode confirmed unchanged"))) {
            qInfo().noquote() << "RGB upload deferred:" << message;
            emit changed();
        } else
            fail(message);
    }
}

void Backend::applyStatus(const QJsonObject &status)
{
    // A fresh status supersedes any earlier transient problem; errors
    // that persist re-report on their own reply path.
    m_problem.clear();
    m_connected = status.value(QStringLiteral("connected")).toBool(false);
    m_experimentalRgbEffects = m_connected
        && status.value(QStringLiteral("experimental_rgb_effects")).toBool(false);
    m_model = status.value(QStringLiteral("model")).toString();
    m_currentRpm = status.value(QStringLiteral("current_rpm")).toInt(0);
    m_targetRpm = status.value(QStringLiteral("target_rpm")).toInt(0);
    m_manual = status.value(QStringLiteral("manual")).toBool(false);
    m_manualRpm = status.value(QStringLiteral("manual_rpm")).toInt(0);
    m_supply = status.value(QStringLiteral("supply")).toString();
    m_transport = status.value(QStringLiteral("transport")).toString();
    const QJsonValue standby = status.value(QStringLiteral("standby"));
    if (standby.isString() && !standby.toString().isEmpty())
        m_standby = standby.toString();

    const QJsonValue ceiling = status.value(QStringLiteral("supply_max_rpm"));
    m_supplyMaxRpm = ceiling.isDouble() ? ceiling.toInt() : 4000;

    // The daemon tells us what it last told the strip, which is the only way to
    // know what is playing: the cooler cannot be asked. Skip it while a local
    // edit is still on its way out, or the answer would undo the click.
    if (!m_lightTimer.isActive()) {
        const QJsonValue reported = status.value(QStringLiteral("lighting"));
        if (reported.isObject()) {
            const QJsonObject lighting = reported.toObject();
            const QJsonObject modeObject = lighting.value(QStringLiteral("mode")).toObject();
            const QString mode = modeObject.value(QStringLiteral("mode")).toString();
            if (mode == QLatin1String("off") || mode == QLatin1String("static")
                || mode == QLatin1String("effect"))
                m_lightMode = mode;

            const QJsonObject color = modeObject.value(QStringLiteral("color")).toObject();
            if (!color.isEmpty()) {
                const QColor rgb(color.value(QStringLiteral("r")).toInt(),
                                 color.value(QStringLiteral("g")).toInt(),
                                 color.value(QStringLiteral("b")).toInt());
                if (rgb.isValid())
                    m_lightColor = rgb.name(QColor::HexRgb).toUpper();
            }

            const QJsonValue effect = modeObject.value(QStringLiteral("effect"));
            if (effect.isDouble())
                m_lightEffect = qBound(1, effect.toInt(), 5);

            const QJsonValue brightness = lighting.value(QStringLiteral("brightness"));
            if (brightness.isDouble())
                m_lightBrightness = qBound(0, brightness.toInt(), 100);

            const QJsonValue indicators = lighting.value(QStringLiteral("indicators"));
            if (indicators.isBool())
                m_lightIndicators = indicators.toBool();
        }
        // Daemon-reported strip power (startup query cache) keeps the
        // toggle truthful across restarts when no lighting config came.
        const QJsonValue stripOn = status.value(QStringLiteral("strip_on"));
        if (stripOn.isBool()) {
            if (stripOn.toBool() && m_lightMode == QLatin1String("off"))
                m_lightMode = QStringLiteral("static");
            else if (!stripOn.toBool() && m_lightMode == QLatin1String("static"))
                m_lightMode = QStringLiteral("off");
        }
    }

    m_demands.clear();
    for (const QJsonValue &value : status.value(QStringLiteral("demands")).toArray()) {
        const QJsonObject demand = value.toObject();
        m_demands.append(QVariantMap{
            {QStringLiteral("name"), demand.value(QStringLiteral("name")).toString()},
            {QStringLiteral("temp"), demand.value(QStringLiteral("temp_c")).toInt(0)},
            {QStringLiteral("rpm"), demand.value(QStringLiteral("rpm")).toInt(0)},
            {QStringLiteral("panic"), demand.value(QStringLiteral("panic")).toBool(false)},
        });
    }

    // Read gear-aware state from daemon
    m_smartMode = status.value(QStringLiteral("smart_mode")).toBool(false);
    m_fixedGear = status.value(QStringLiteral("fixed_gear")).toBool(false);
    m_curvePreset = status.value(QStringLiteral("curve_preset")).toString();
    // Status may omit curves even when get_config reports them. Only an explicit
    // field replaces the readback; never infer which curve is the Custom preset.
    if (status.contains(QStringLiteral("curves")))
        m_curves = status.value(QStringLiteral("curves")).toArray().toVariantList();

    emit changed();
}

void Backend::applySensors(const QJsonObject &reply)
{
    struct Row {
        int rank;
        QVariantMap row;
    };

    QList<Row> rows;
    QSet<QString> seen;

    for (const QJsonValue &value : reply.value(QStringLiteral("sensors")).toArray()) {
        const QJsonObject sensor = value.toObject();
        if (!worthShowing(sensor))
            continue;

        const QJsonValue reading = sensor.value(QStringLiteral("temp_c"));
        if (!reading.isDouble())
            continue;

        const QString key = rowKey(sensor);
        if (seen.contains(key))
            continue;
        seen.insert(key);

        rows.append(Row{
            rowRank(sensor),
            QVariantMap{
                {QStringLiteral("name"), rowName(sensor)},
                {QStringLiteral("value"), reading.toInt()},
                {QStringLiteral("chip"), sensor.value(QStringLiteral("hwmon")).toString()},
            },
        });
    }

    std::sort(rows.begin(), rows.end(), [](const Row &a, const Row &b) {
        return a.rank < b.rank;
    });

    m_temps.clear();
    for (int i = 0; i < rows.size() && i < 4; ++i)
        m_temps.append(rows.at(i).row);

    emit changed();
}

void Backend::applyGears(const QJsonObject &reply)
{
    m_gears.clear();
    for (const QJsonValue &value : reply.value(QStringLiteral("gears")).toArray()) {
        const QJsonObject gear = value.toObject();
        m_gears.append(QVariantMap{
            {QStringLiteral("name"), gear.value(QStringLiteral("name")).toString()},
            {QStringLiteral("rpm"), gear.value(QStringLiteral("rpm")).toInt(0)},
            {QStringLiteral("allowed"), gear.value(QStringLiteral("allowed")).toBool(false)},
        });
    }

    emit changed();
}

void Backend::applyConfig(const QJsonObject &reply)
{
    m_configWritable = reply.value(QStringLiteral("writable")).toBool(true);

    const QJsonObject config = reply.value(QStringLiteral("config")).toObject();
    m_curvePreset = config.value(QStringLiteral("curve_preset")).toString();
    m_curves = config.value(QStringLiteral("curves")).toArray().toVariantList();
    const QString standby = config.value(QStringLiteral("standby")).toString();
    if (!standby.isEmpty())
        m_standby = standby;

    const QJsonValue smartVal = config.value(QStringLiteral("smart_mode"));
    if (smartVal.isBool()) {
        m_smartMode = smartVal.toBool();
    }
    const QJsonValue curveVal = config.value(QStringLiteral("current_curve"));
    if (curveVal.isDouble()) {
        m_currentCurve = curveVal.toInt();
    }

    emit changed();
}

namespace {
QString customCurvePath()
{
    return QStandardPaths::writableLocation(QStandardPaths::AppConfigLocation)
        + QStringLiteral("/custom-curve.json");
}

bool validSavedCurve(const QVariantList &points)
{
    if (points.size() != 8)
        return false;
    double previous = 29;
    for (const auto &entry : points) {
        const auto point = entry.toMap();
        const auto temperature = QJsonValue::fromVariant(point.value("temp_c"));
        const auto speed = QJsonValue::fromVariant(point.value("rpm"));
        if (!temperature.isDouble() || !speed.isDouble())
            return false;
        const double t = temperature.toDouble(), r = speed.toDouble();
        if (!std::isfinite(t) || !std::isfinite(r) || t != std::floor(t)
            || r != std::floor(r) || t <= previous || t > 100 || r < 500 || r > 4000)
            return false;
        previous = t;
    }
    return true;
}
}

QVariantList Backend::savedCustomCurve() const
{
    QFile file(customCurvePath());
    if (!file.open(QIODevice::ReadOnly))
        return {};
    const auto points = QJsonDocument::fromJson(file.readAll()).array().toVariantList();
    return validSavedCurve(points) ? points : QVariantList{};
}

bool Backend::saveCustomCurve(const QVariantList &points)
{
    if (!validSavedCurve(points))
        return false;
    const QString path = customCurvePath();
    if (!QDir().mkpath(QFileInfo(path).absolutePath()))
        return false;
    QSaveFile file(path);
    const auto bytes = QJsonDocument(QJsonArray::fromVariantList(points)).toJson();
    if (!file.open(QIODevice::WriteOnly) || file.write(bytes) != bytes.size() || !file.commit())
        return false;
    emit changed();
    return true;
}

bool Backend::setCustomCurve(const QVariantList &points)
{
    if (points.size() != 8 || m_command.state() != QLocalSocket::ConnectedState)
        return false;

    const int maximum = qMin(4000, m_supplyMaxRpm);
    QJsonArray encoded;
    int previousTemperature = 29;
    for (const QVariant &value : points) {
        const QVariantMap point = value.toMap();
        const QJsonValue temperature = QJsonValue::fromVariant(point.value(QStringLiteral("temp_c")));
        const QJsonValue speed = QJsonValue::fromVariant(point.value(QStringLiteral("rpm")));
        if (!temperature.isDouble() || !speed.isDouble())
            return false;

        const double temp = temperature.toDouble();
        const double rpm = speed.toDouble();
        if (!std::isfinite(temp) || !std::isfinite(rpm)
            || temp != std::floor(temp) || rpm != std::floor(rpm)
            || temp < 30 || temp > 100 || temp <= previousTemperature
            || rpm < 500 || rpm > maximum)
            return false;

        previousTemperature = static_cast<int>(temp);
        encoded.append(QJsonObject{{QStringLiteral("temp_c"), previousTemperature},
                                   {QStringLiteral("rpm"), static_cast<int>(rpm)}});
    }

    // Validate the whole request before sending. Do not manufacture readback or
    // activate Smart separately: a rejected curve must not change cooling mode.
    send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_curve_preset")},
                    {QStringLiteral("preset"), QStringLiteral("custom")},
                    {QStringLiteral("points"), encoded}});
    return true;
}

void Backend::fail(const QString &message)
{
    m_problem = message;
    emit changed();
}

/// Select a curve preset: 0=Quiet, 1=Performance, 2=Custom
void Backend::setCurvePreset(int preset)
{
    // Clamp to valid presets: 0=Quiet, 1=Performance, 2=Custom
    preset = qBound(0, preset, 2);
    static const QString names[]{QStringLiteral("quiet"), QStringLiteral("performance"),
                                 QStringLiteral("custom")};
    const QString targetName = names[preset];
    const bool changedPreset = (targetName != m_curvePreset);
    const bool resumeAuto = !m_smartMode;
    if (!changedPreset && !resumeAuto)
        return;
    m_currentCurve = preset;
    m_curvePreset = targetName;
    if (changedPreset) {
        send(QJsonObject{{QStringLiteral("request"), QStringLiteral("set_curve_preset")},
                         {QStringLiteral("preset"), targetName}});
    }
    // Selecting a curve is an explicit request to resume Auto.
    if (resumeAuto)
        setAutomatic();
    emit changed();
}