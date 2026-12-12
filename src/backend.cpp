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
    checkForUpdates();
}

bool Backend::isVersionNewer(const QString &latest, const QString &current) const
{
    return versionGreater(latest, current);
}

void Backend::checkForUpdates()
{
    if (m_updateReply || QStandardPaths::isTestModeEnabled()
        || qEnvironmentVariableIsSet("FLYDIGI_DISABLE_UPDATE_CHECK"))
        return;
    QNetworkRequest request{
        QStringLiteral("https://api.github.com/repos/ddoblejotadev/flydigi-bs2pro-linux/releases/latest")};
    request.setHeader(QNetworkRequest::UserAgentHeader,
                      QStringLiteral("flydigi-bs2pro-linux/%1")
                          .arg(QCoreApplication::applicationVersion()));
    m_updateReply = m_network.get(request);
    connect(m_updateReply, &QNetworkReply::finished, this, &Backend::onUpdateReplyFinished);
}

void Backend::onUpdateReplyFinished()
{
    auto *reply = m_updateReply;
    m_updateReply = nullptr;
    if (!reply)
        return;
    reply->deleteLater();
    if (reply->error() != QNetworkReply::NoError) {
        qInfo().noquote() << "Update check failed:" << reply->errorString();
        return;
    }
    QJsonParseError error{};
    const QJsonDocument document = QJsonDocument::fromJson(reply->readAll(), &error);
    if (error.error != QJsonParseError::NoError || !document.isObject())
        return;
    const QJsonObject release = document.object();
    const QString tag = release.value(QStringLiteral("tag_name")).toString();
    const QString current = QCoreApplication::applicationVersion();
    if (tag.isEmpty() || current.isEmpty() || !isVersionNewer(tag, current))
        return;
    m_latestVersion = tag.startsWith(QLatin1Char('v')) ? tag.mid(1) : tag;
    m_releaseUrl = release.value(QStringLiteral("html_url")).toString();
    m_updateAvailable = true;
    emit changed();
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
    const QJsonObject state{{QStringLiteral("lightMode"), m_lightMode},
                            {QStringLiteral("speed"), m_rgbEffectSpeed},
                            {QStringLiteral("presetEffect"), m_presetEffect}};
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