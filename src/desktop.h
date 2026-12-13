#pragma once
#include <QtCore/QMimeData>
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
    QGuiApplication::setWindowIcon(QIcon(QStringLiteral(":/qt/qml/CortexIO/packaging/cortexio.svg")));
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
