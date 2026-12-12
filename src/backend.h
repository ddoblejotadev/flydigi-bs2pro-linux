#pragma once

#include <QByteArray>
#include <QFile>
#include <QJsonObject>
#include <QLocalSocket>
#include <QNetworkAccessManager>
#include <QObject>
#include <QStringList>
#include <QTimer>
#include <QVariantList>

#include <memory>

/// Client for the built-in flydigi-bs2pro-linux daemon.
///
/// The daemon speaks newline-delimited JSON over a unix socket: one connection
/// for requests, another one subscribed to the live status stream. Nothing here
/// owns the cooler; the daemon does, and this only asks it things.
class Backend : public QObject
{
    Q_OBJECT

    Q_PROPERTY(bool connected READ connected NOTIFY changed)
    Q_PROPERTY(bool experimentalRgbEffects READ experimentalRgbEffects NOTIFY changed)
    Q_PROPERTY(int rgbEffectSpeed READ rgbEffectSpeed WRITE setRgbEffectSpeed NOTIFY changed)
    Q_PROPERTY(QString presetEffect READ presetEffect WRITE setPresetEffect NOTIFY changed)
    Q_PROPERTY(int presetOverridesVersion READ presetOverridesVersion NOTIFY changed)
    Q_PROPERTY(QString socketPath READ socketPath NOTIFY changed)
    Q_PROPERTY(QString model READ model NOTIFY changed)
    Q_PROPERTY(int currentRpm READ currentRpm NOTIFY changed)
    Q_PROPERTY(int targetRpm READ targetRpm NOTIFY changed)
    Q_PROPERTY(bool manual READ manual NOTIFY changed)
    Q_PROPERTY(int manualRpm READ manualRpm NOTIFY changed)
    Q_PROPERTY(int supplyMaxRpm READ supplyMaxRpm NOTIFY changed)
    Q_PROPERTY(QString supply READ supply NOTIFY changed)
    Q_PROPERTY(QString transport READ transport NOTIFY changed)
    Q_PROPERTY(QString leading READ leading NOTIFY changed)
    Q_PROPERTY(QString standby READ standby NOTIFY changed)
    Q_PROPERTY(bool stripOn READ stripOn NOTIFY changed)
    Q_PROPERTY(QString lightMode READ lightMode NOTIFY changed)
    Q_PROPERTY(QString lightColor READ lightColor NOTIFY changed)
    Q_PROPERTY(QStringList lightColors READ lightColors NOTIFY changed)
    Q_PROPERTY(int lightColorLimit READ lightColorLimit CONSTANT)
    Q_PROPERTY(int lightEffect READ lightEffect NOTIFY changed)
    Q_PROPERTY(int lightBrightness READ lightBrightness NOTIFY changed)
    Q_PROPERTY(int lightSpeed READ lightSpeed NOTIFY changed)
    Q_PROPERTY(bool lightIndicators READ lightIndicators NOTIFY changed)
    Q_PROPERTY(bool configWritable READ configWritable NOTIFY changed)
    Q_PROPERTY(QVariantList temps READ temps NOTIFY changed)
    Q_PROPERTY(QVariantList gears READ gears NOTIFY changed)
    Q_PROPERTY(QVariantList demands READ demands NOTIFY changed)
    Q_PROPERTY(bool smartMode READ smartMode NOTIFY changed)
    Q_PROPERTY(bool fixedGear READ fixedGear NOTIFY changed)
    Q_PROPERTY(QString curvePreset READ curvePreset NOTIFY changed)
    Q_PROPERTY(int currentCurve READ currentCurve NOTIFY changed)
    Q_PROPERTY(QVariantList curves READ curves NOTIFY changed)
    Q_PROPERTY(QString problem READ problem NOTIFY changed)
    Q_PROPERTY(QVariantList savedCustomCurve READ savedCustomCurve NOTIFY changed)
    Q_PROPERTY(bool updateAvailable READ updateAvailable NOTIFY changed)
    Q_PROPERTY(QString latestVersion READ latestVersion NOTIFY changed)
    Q_PROPERTY(QString releaseUrl READ releaseUrl NOTIFY changed)
    Q_PROPERTY(QString updateState READ updateState NOTIFY changed)
    Q_PROPERTY(int updateProgress READ updateProgress NOTIFY changed)
    Q_PROPERTY(QString updateError READ updateError NOTIFY changed)
    Q_PROPERTY(QString releaseNotes READ releaseNotes NOTIFY changed)
    Q_PROPERTY(bool canInstallUpdate READ canInstallUpdate NOTIFY changed)

public:
    explicit Backend(QObject *parent = nullptr);

    void setSocketPath(const QString &path);
    void start();

    QString socketPath() const { return m_socketPath; }
    bool connected() const { return m_connected; }
    bool experimentalRgbEffects() const { return m_experimentalRgbEffects; }
    /// Preset animation speed as a 1..100 slider percent (100 = fastest).
    int rgbEffectSpeed() const { return m_rgbEffectSpeed; }
    QString presetEffect() const { return m_presetEffect; }
    int presetOverridesVersion() const { return m_presetOverridesVersion; }
    QString model() const { return m_model; }
    int currentRpm() const { return m_currentRpm; }
    int targetRpm() const { return m_targetRpm; }
    bool manual() const { return m_manual; }
    int manualRpm() const { return m_manualRpm; }
    int supplyMaxRpm() const { return m_supplyMaxRpm; }
    bool smartMode() const { return m_smartMode; }
    bool fixedGear() const { return m_fixedGear; }
    QString curvePreset() const { return m_curvePreset; }
    int currentCurve() const { return m_currentCurve; }
    /// Daemon curve objects, including their points; no preset/index mapping implied.
    QVariantList curves() const { return m_curves; }
    QString supply() const { return m_supply; }
    QString transport() const { return m_transport; }
    QString leading() const { return m_leading; }
    QString standby() const { return m_standby; }
    /// Enabled according to the selected/reported mode, not a hardware switch query.
    bool stripOn() const { return m_lightMode != QLatin1String("off"); }
    QString lightMode() const { return m_lightMode; }
    QString lightColor() const { return m_lightColor; }
    /// Retained static selection, not the colors of a built-in effect.
    QStringList lightColors() const;
    int lightColorLimit() const { return 1; }
    int lightEffect() const { return m_lightEffect; }
    int lightBrightness() const { return m_lightBrightness; }
    int lightSpeed() const { return m_lightSpeed; }
    bool lightIndicators() const { return m_lightIndicators; }
    bool configWritable() const { return m_configWritable; }
    QVariantList temps() const { return m_temps; }
    QVariantList gears() const { return m_gears; }
    QVariantList demands() const { return m_demands; }
    QString problem() const { return m_problem; }
    QVariantList savedCustomCurve() const;
    QString updateState() const { return m_updateState; }
    int updateProgress() const { return m_updateProgress; }
    QString updateError() const { return m_updateError; }
    QString releaseNotes() const { return m_releaseNotes; }
    /// True only for installed builds that can swap their own AppImage.
    bool canInstallUpdate() const;
    /// True when `latest` is newer than the running version and was not dismissed.
    Q_INVOKABLE bool shouldOfferUpdate(const QString &latest) const;
    bool updateAvailable() const { return m_updateAvailable; }
    QString latestVersion() const { return m_latestVersion; }
    QString releaseUrl() const { return m_releaseUrl; }
    /// True when `latest` is a strictly newer dotted version than `current`.
    Q_INVOKABLE bool isVersionNewer(const QString &latest, const QString &current) const;

public slots:
    /// Ask the daemon for everything a fresh window needs.
    void refreshAll();

    /// Best-effort check for a newer release; failures are silent and
    /// never surface as a problem banner.
    void checkForUpdates();
    void maybeCheckForUpdates();
    void startUpdateDownload();
    void cancelUpdateDownload();
    void dismissUpdate();
    void openReleasePage();
    void copyInstallerCommand();
    void relaunchAfterUpdate();

    /// Hold a speed by hand. Zero is a stop, not "release".
    void holdSpeed(int rpm);

    /// Give the cooler back to its fan curves.
    void releaseManual();
    void setAutomatic();
    /// UI indices 0/1/2 map to daemon names quiet/performance/custom.
    void setCurvePreset(int preset);

    /// Submit exactly eight {temp_c, rpm} points: integral 30..100 C,
    /// strictly increasing temperatures, RPM 500..min(supplyMaxRpm, 4000).
    /// Returns false without side effects for invalid input or no connection.
    /// True means submitted, not acknowledged or persisted. Readback is daemon-owned.
    bool setCustomCurve(const QVariantList &points);
    /// Save locally without sending a device command; failure preserves the old file.
    bool saveCustomCurve(const QVariantList &points);

    /// Rewrite one of the four speeds stored in the cooler.
    void writeGear(const QString &name, int rpm);

    /// off, instant or delayed.
    void setStandby(const QString &mode);

    /// Light or dark the side strip. Turning it back on uses a static colour,
    /// because the cooler cannot be asked what it was showing.
    void setStrip(bool on);

    /// off, static or effect: what the side strip should do.
    void setLightMode(const QString &mode);

    /// A solid colour, given as "#RRGGBB". Also switches to static mode.
    void setLightColor(const QString &color);

    /// Accept exactly one #RRGGBB color and select static mode. Empty, malformed
    /// or multi-color input returns false without changing state or scheduling a
    /// write. True means a local debounced edit, not delivery or persistence.
    /// The current daemon has no verified sequence or animation-speed fields.
    bool setLightColors(const QStringList &colors);

    /// One of the five presets burned into the firmware (1-5).
    void setLightEffect(int effect);
    void setRgbEffectSpeed(int percent);
    void setPresetEffect(const QString &effect);
    /// Saved per-effect color sequence (#RRGGBB list), or the official
    /// defaults when the user never overrode this effect.
    QVariantList presetColorList(const QString &effect) const;
    bool hasPresetColorOverride(const QString &effect) const;
    void setPresetColors(const QString &effect, const QVariantList &colors,
                         const QString &name = QString(), int speedPct = 95);
    QString presetCustomName(const QString &effect) const;
    int presetSpeedFor(const QString &effect) const;
    void resetPresetColors(const QString &effect);
    /// One animation frame (slot 0..9, six LEDs) of an effect with the
    /// given colors, mirroring the daemon/service frame conversion.
    QVariantList presetPreviewFrame(const QString &effect, const QVariantList &colors,
                                    int slot) const;

    /// Send one explicitly confirmed experimental renderer effect request.
    bool sendExperimentalRgbEffect(const QString &effect);

    /// Strip brightness, 0-100. The gear lights keep their own setting.
    void setLightBrightness(int percent);

    /// Animation speed in the official 10..2550 scale.
    void setLightSpeed(int speed);

    /// The small LEDs behind the gear marks, which are a separate light.
    void setLightIndicators(bool on);

signals:
    void changed();

private:
    void tryConnect();
    void send(const QJsonObject &request);
    void dispatch(const QByteArray &line);
    void applyStatus(const QJsonObject &status);
    void applySensors(const QJsonObject &reply);
    void applyGears(const QJsonObject &reply);
    void applyConfig(const QJsonObject &reply);
    void pushLighting();
    void saveGuiState() const;
    void sendLighting();
    void onUpdateReplyFinished();
    void onSumsFinished();
    void onDownloadFinished();
    void resolveLatestTagFallback();
    void finishUpdateCheck(const QString &tag, const QString &notes,
                           const QString &assetUrl, const QString &sumsUrl,
                           const QString &assetName, const QString &htmlUrl,
                           const QString &etag);
    void setUpdateState(const QString &state);
    void failUpdate(const QString &message);
    QString updateInstallRoot() const;
    bool updateDue() const;
    void fail(const QString &message);
    void readLines(QLocalSocket *socket, QByteArray &buffer);

    QLocalSocket m_command;
    QLocalSocket m_stream;
    QTimer m_reconnect;
    QTimer m_statusTimer;
    /// Lighting is written to the device a third of a second at a time, so a
    /// dragged slider coalesces into one write instead of thirty.
    QTimer m_lightTimer;

    QString m_socketPath;
    QByteArray m_commandBuffer;
    QByteArray m_streamBuffer;

    bool m_connected = false;
    bool m_experimentalRgbEffects = false;
    QString m_model;
    int m_currentRpm = 0;
    int m_targetRpm = 0;
    bool m_manual = false;
    int m_manualRpm = 0;
    bool m_smartMode = false;
    bool m_fixedGear = false;
    QString m_curvePreset;
    int m_currentCurve = 0;
    QVariantList m_curves;
    int m_supplyMaxRpm = 4000;
    QString m_supply;
    QString m_transport;
    QString m_leading;
    QString m_standby = QStringLiteral("delayed");
    QString m_lightMode = QStringLiteral("off");
    QString m_lightColor = QStringLiteral("#22D3EE");
    int m_lightEffect = 5;
    int m_rgbEffectSpeed = 95;
    QString m_presetEffect = QStringLiteral("Rainbow");
    QVariantMap m_presetColorOverrides;
    int m_presetOverridesVersion = 0;
    int m_lightBrightness = 100;
    int m_lightSpeed = 500;
    bool m_lightIndicators = true;
    bool m_configWritable = true;
    QVariantList m_temps;
    QVariantList m_gears;
    QVariantList m_demands;
    QString m_problem;
    bool m_updateAvailable = false;
    QString m_latestVersion;
    QString m_releaseUrl;
    QNetworkAccessManager m_network;
    QNetworkReply *m_updateReply = nullptr;
    QString m_updateState = QStringLiteral("idle");
    int m_updateProgress = 0;
    QString m_updateError;
    QString m_releaseNotes;
    QString m_assetUrl;
    QString m_sumsUrl;
    QString m_assetName;
    QString m_expectedSha256;
    qint64 m_lastCheckEpoch = 0;
    QString m_updateEtag;
    QString m_dismissedVersion;
    bool m_updateInstalled = false;
    bool m_updateCancelled = false;
    QTimer m_updateTimer;
    QNetworkReply *m_sumsReply = nullptr;
    QNetworkReply *m_downloadReply = nullptr;
    std::unique_ptr<QFile> m_downloadFile;
};
