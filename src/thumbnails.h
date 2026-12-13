#pragma once
// Thumbnails in the freedesktop cache shared with Dolphin and Gwenview, made off the GUI thread.
#include <QtCore/QCryptographicHash>
#include <QtCore/QDateTime>
#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QRunnable>
#include <QtCore/QSaveFile>
#include <QtCore/QStandardPaths>
#include <QtCore/QStringList>
#include <QtCore/QThreadPool>
#include <QtCore/QUrl>
#include <QtGui/QGuiApplication>
#include <QtGui/QImageReader>
#include <QtGui/QWindow>
#include <QtQml/QQmlEngine>
#include <QtQuick/QQuickImageProvider>
#include <algorithm>

inline QImage thumbnailFor(const QString &file, bool large)
{
    const QFileInfo info(file);
    const QString cache = QStandardPaths::writableLocation(QStandardPaths::GenericCacheLocation)
        + QStringLiteral("/thumbnails");
    if (!info.isFile() || info.isSymLink() || info.absoluteFilePath().startsWith(cache + u'/'))
        return {};
    const QByteArray uri = QUrl::fromLocalFile(info.absoluteFilePath()).toEncoded();
    const QString folder = cache + (large ? QStringLiteral("/large") : QStringLiteral("/normal"));
    const QString target = folder + u'/'
        + QString::fromLatin1(QCryptographicHash::hash(uri, QCryptographicHash::Md5).toHex())
        + QStringLiteral(".png");
    const QString mtime = QString::number(info.lastModified().toSecsSinceEpoch());

    QImage saved(target);
    if (!saved.isNull() && saved.text(QStringLiteral("Thumb::URI")).toUtf8() == uri
        && saved.text(QStringLiteral("Thumb::MTime")) == mtime)
        return saved;

    const int edge = large ? 256 : 128;
    QImageReader reader(info.absoluteFilePath());
    reader.setAutoTransform(true);
    const QSize size = reader.size();
    // Formats such as JPEG decode directly at the reduced size.
    if (size.isValid() && (size.width() > edge || size.height() > edge))
        reader.setScaledSize(size.scaled(edge, edge, Qt::KeepAspectRatio));
    QImage image = reader.read();
    if (image.isNull())
        return {};
    if (image.width() > edge || image.height() > edge)
        image = image.scaled(edge, edge, Qt::KeepAspectRatio, Qt::SmoothTransformation);
    image.setText(QStringLiteral("Thumb::URI"), QString::fromUtf8(uri));
    image.setText(QStringLiteral("Thumb::MTime"), mtime);
    image.setText(QStringLiteral("Thumb::Size"), QString::number(info.size()));
    image.setText(QStringLiteral("Software"), QStringLiteral("CortexIO"));

    const auto owner = QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner;
    if (QDir().mkpath(folder)) {
        QFile::setPermissions(cache, owner);
        QFile::setPermissions(folder, owner);
        QSaveFile out(target);
        if (out.open(QIODevice::WriteOnly)) {
            out.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner);
            if (image.save(&out, "PNG"))
                out.commit();
            else
                out.cancelWriting();
        }
    }
    return image;
}

class ThumbnailResponse : public QQuickImageResponse, public QRunnable
{
public:
    ThumbnailResponse(QString file, bool large) : m_file(std::move(file)), m_large(large)
    {
        setAutoDelete(false);
    }
    QQuickTextureFactory *textureFactory() const override
    {
        return QQuickTextureFactory::textureFactoryForImage(m_image);
    }
    // An error lets the view keep the file icon for files without a thumbnail.
    QString errorString() const override
    {
        return m_image.isNull() ? QStringLiteral("No thumbnail") : QString();
    }
    // The engine keeps a response until it reports finished, so `this` is alive when posted;
    // the worker touches nothing afterwards and the response finishes in its own thread.
    void run() override
    {
        QImage image = thumbnailFor(m_file, m_large);
        QMetaObject::invokeMethod(
            this,
            [this, image = std::move(image)]() mutable {
                m_image = std::move(image);
                emit finished();
            },
            Qt::QueuedConnection);
    }

private:
    QString m_file;
    bool m_large;
    QImage m_image;
};

class ThumbnailProvider : public QQuickAsyncImageProvider
{
public:
    ThumbnailProvider()
    {
        // Leave cores to the interface and the file workers on small machines.
        m_pool.setMaxThreadCount(std::clamp(QThread::idealThreadCount() / 2, 1, 4));
    }
    // At shutdown, drop requests that have not started instead of running them for responses
    // the engine is tearing down.
    ~ThumbnailProvider() override
    {
        m_pool.clear();
        m_pool.waitForDone();
    }
    // The id is the hex-encoded path bytes, a slash and the modification time that keeps the
    // in-memory image cache from serving an edited file's old thumbnail.
    QQuickImageResponse *requestImageResponse(const QString &id, const QSize &requested) override
    {
        const QByteArray path = QByteArray::fromHex(id.section(u'/', 0, 0).toLatin1());
        const bool large = std::max(requested.width(), requested.height()) > 128;
        auto *response = new ThumbnailResponse(QFile::decodeName(path), large);
        m_pool.start(response);
        return response;
    }

private:
    QThreadPool m_pool;
};

inline void installThumbnails()
{
    const auto windows = QGuiApplication::topLevelWindows();
    if (auto *engine = windows.isEmpty() ? nullptr : qmlEngine(windows.first()))
        engine->addImageProvider(QStringLiteral("thumb"), new ThumbnailProvider);
}

inline QStringList thumbnailFormats()
{
    // EPS and PostScript run Ghostscript; PDF is a document, not an image.
    static const QList<QByteArray> excluded{"eps", "epsf", "epsi", "ps", "pdf"};
    QStringList formats;
    for (const auto &format : QImageReader::supportedImageFormats())
        if (!excluded.contains(format.toLower()))
            formats.append(QString::fromLatin1(format.toLower()));
    return formats;
}
