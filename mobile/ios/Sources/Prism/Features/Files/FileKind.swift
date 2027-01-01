import Foundation
import PrismCore
import PrismShared

/// What Prism does with a file, by the end of its name.
nonisolated enum FileKind: Sendable {
    case video, music, picture, archive, folder, other

    private static let videos: Set = ["mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "flv", "mpg", "mpeg", "ts", "mts", "m2ts", "3gp", "ogv", "vob", "f4v"]
    private static let sounds: Set = ["mp3", "m4a", "aac", "flac", "wav", "ogg", "oga", "opus", "wma", "aif", "aiff", "alac", "ape", "wv", "m4b", "amr", "ac3", "caf"]
    private static let pictures: Set = ["jpg", "jpeg", "jfif", "png", "webp", "heic", "heif", "avif", "bmp", "tif", "tiff", "gif", "ico"]
    private static let archives: Set = ["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst", "001"]

    init(name: String) {
        let ext = (name as NSString).pathExtension.lowercased()
        self = if Self.videos.contains(ext) { .video } else if Self.sounds.contains(ext) { .music } else if Self.pictures.contains(ext) { .picture }
        else if Self.archives.contains(ext) { .archive } else { .other }
    }

    /// A file that is on the disk: folders are found out too.
    init(path: String) {
        var folder: ObjCBool = false
        self = FileManager.default.fileExists(atPath: path, isDirectory: &folder) && folder.boolValue ? .folder : FileKind(name: path)
    }

    /// The icon and the colour of a file the core hasn't told about yet.
    static func look(_ name: String) -> (icon: String, tint: String) {
        switch FileKind(name: name) {
        case .video: ("file-video", "type-video")
        case .music: ("file-audio", "type-audio")
        case .picture: ("file-image", "type-image")
        case .archive: ("file-archive", "type-archive")
        default:
            switch (name as NSString).pathExtension.lowercased() {
            case "torrent": ("torrent", "type-archive")
            case "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "txt", "odt", "ods", "odp", "rtf", "epub", "md": ("file-document", "type-document")
            default: ("file", "type-other")
            }
        }
    }

    /// The converter knows what to do with it.
    var isMedia: Bool { self == .video || self == .music || self == .picture }
    /// It has something to look at in a list.
    var hasPreview: Bool { isMedia }
}

extension LibraryFile {
    nonisolated var kind: FileKind { isFolder ? .folder : FileKind(name: name) }

    /// The title of a video from the web, else the file's name.
    nonisolated var shown: String { title.flatMap { $0.isEmpty ? nil : $0 } ?? name }
}

extension LibraryFile: Identifiable {
    public var id: String { path }
}
