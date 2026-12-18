#pragma once
#include <cstdint>
#include <QtCore/QDateTime>
#include <QtCore/QLocale>
#include <QtCore/QMimeData>
#include <QtCore/QMimeDatabase>
#include <QtCore/QProcess>
#include <QtCore/QStandardPaths>
#include <QtCore/QUrl>
#include <QtCore/QStringList>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include "thumbnails.h"

inline void configureIcons()
{
    auto paths = QIcon::themeSearchPaths();
    for (const auto &directory : QStandardPaths::standardLocations(QStandardPaths::GenericDataLocation))
        paths.append(directory + QStringLiteral("/icons"));
    paths.removeDuplicates();
    QIcon::setThemeSearchPaths(paths);
    QIcon::setFallbackThemeName(QStringLiteral("breeze"));
    // Type names follow the English interface; dates use the system locale explicitly.
    QLocale::setDefault(QLocale(QLocale::English, QLocale::UnitedStates));
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/qt/qml/CortexIO/packaging/cortexio.svg")));
}

inline QStringList splitCommand(const QString &command)
{
    return QProcess::splitCommand(command);
}

inline void writeClipboard(const QStringList &urls, bool move)
{
    auto mime = new QMimeData;
    QList<QUrl> locations;
    for (const auto &url : urls)
        locations.append(QUrl(url));
    mime->setUrls(locations);
    mime->setData("application/x-kde-cutselection", move ? "1" : "0");
    mime->setData("x-special/gnome-copied-files", (move ? QByteArray("cut\n") : QByteArray("copy\n")) + urls.join('\n').toUtf8());
    QGuiApplication::clipboard()->setMimeData(mime);
}

inline void writeClipboardText(const QString &text)
{
    QGuiApplication::clipboard()->setText(text);
}

inline QStringList readClipboard()
{
    const auto *mime = QGuiApplication::clipboard()->mimeData();
    if (!mime)
        return {};
    QStringList entries;
    if (mime->hasFormat("x-special/gnome-copied-files"))
        return QString::fromUtf8(mime->data("x-special/gnome-copied-files")).split('\n', Qt::SkipEmptyParts);
    entries.append(mime->data("application/x-kde-cutselection") == "1" ? "cut" : "copy");
    for (const auto &url : mime->urls())
        entries.append(QString::fromUtf8(url.toEncoded()));
    return entries;
}

inline bool hasWindow()
{
    return !QGuiApplication::topLevelWindows().isEmpty();
}

// Icon name and type name by file name only, without reading the file.
inline QStringList mimeInfo(const QString &name)
{
    static const QMimeDatabase database;
    const auto type = database.mimeTypeForFile(name, QMimeDatabase::MatchExtension);
    if (type.isDefault())
        return {};
    auto icon = type.iconName();
    if (!QIcon::hasThemeIcon(icon))
        icon = type.genericIconName();
    return {icon, type.comment()};
}

inline QString dateText(std::int64_t seconds)
{
    const auto time = QDateTime::fromSecsSinceEpoch(seconds);
    const auto today = QDate::currentDate();
    const auto locale = QLocale::system();
    const auto clock = locale.toString(time.time(), QLocale::ShortFormat);
    if (time.date() == today)
        return QStringLiteral("Today, ") + clock;
    if (time.date() == today.addDays(-1))
        return QStringLiteral("Yesterday, ") + clock;
    return locale.toString(time, QLocale::ShortFormat);
}
