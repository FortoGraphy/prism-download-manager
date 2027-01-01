import CoreTransferable
import Foundation
import PhotosUI
import PrismShared
import SwiftUI
import UniformTypeIdentifiers

/// Files picked for sending. They are read where they are; only photos have to be copied out of
/// the library first, and the copies go when the transfer is over.
nonisolated enum SendFiles {
    final class Held: Sendable, Equatable {
        let files: [URL]
        /// Opened with the permission of the system's file picker.
        private let opened: [URL]
        private let copies: [URL]
        private let over = Locked(false)

        init(files: [URL], opened: [URL] = [], copies: [URL] = []) { (self.files, self.opened, self.copies) = (files, opened, copies) }

        func release() {
            let first = over.withLock { was in
                defer { was = true }
                return !was
            }
            guard first else { return }
            opened.forEach { $0.stopAccessingSecurityScopedResource() }
            copies.forEach { try? FileManager.default.removeItem(at: $0) }
        }

        static func == (a: Held, b: Held) -> Bool { a === b }
    }

    /// Files that wait in the app already. Copies made of another app's files go afterwards; a
    /// download of the user's never does.
    static func here(_ files: [URL]) -> Held {
        let shared = Folders.shared.standardizedFileURL.path
        return Held(files: files, copies: files.map { $0.deletingLastPathComponent() }.filter { $0.deletingLastPathComponent().standardizedFileURL.path == shared })
    }

    static let folder = Folders.cache.appendingPathComponent("Send", isDirectory: true)

    /// Files and folders from the system's picker. What is only in iCloud comes down first.
    static func open(_ urls: [URL]) async throws -> Held {
        let opened = urls.filter { $0.startAccessingSecurityScopedResource() }
        return try await Task.detached(priority: .userInitiated) {
            for u in urls {
                var trouble: NSError?
                var readable = false
                NSFileCoordinator().coordinate(readingItemAt: u, options: .withoutChanges, error: &trouble) { readable = FileManager.default.isReadableFile(atPath: $0.path) }
                if !readable {
                    opened.forEach { $0.stopAccessingSecurityScopedResource() }
                    throw Problem(tk("A file to send couldn’t be read."), detail: trouble.map { String(describing: $0) })
                }
            }
            return Held(files: urls, opened: opened)
        }.value
    }

    /// Photos and videos as they are in the library.
    static func copy(_ photos: [PhotosPickerItem]) async throws -> Held {
        var files: [URL] = []
        for p in photos {
            do {
                guard let f = try await p.loadTransferable(type: Photo.self) else { throw Problem(tk("The photo couldn't be read.")) }
                files.append(f.url)
                try Task.checkCancellation()
            } catch {
                files.forEach { try? FileManager.default.removeItem(at: $0.deletingLastPathComponent()) }
                throw error
            }
        }
        return Held(files: files, copies: files.map { $0.deletingLastPathComponent() })
    }

    struct Photo: Transferable {
        let url: URL

        static var transferRepresentation: some TransferRepresentation {
            FileRepresentation(importedContentType: .item) { try take($0.file) }
            FileRepresentation(importedContentType: .movie) { try take($0.file) }
            FileRepresentation(importedContentType: .image) { try take($0.file) }
        }

        /// The system's file is gone after this call. Each has a folder of its own, so two photos
        /// of one name keep it.
        private static func take(_ file: URL) throws -> Photo {
            let dir = SendFiles.folder.appendingPathComponent(UUID().uuidString, isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let to = dir.appendingPathComponent(Folders.safe(file.lastPathComponent) ?? "photo")
            try FileManager.default.copyItem(at: file, to: to)
            return Photo(url: to)
        }
    }

    /// Copies from a run the system ended.
    static func sweep() { try? FileManager.default.removeItem(at: folder) }
}
