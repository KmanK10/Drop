import UIKit
import UniformTypeIdentifiers

/// Stages shared files for the running Drop app. This process does not have the
/// content key and does not talk to the server.
public final class ShareViewController: UIViewController {
    private let label = UILabel()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.969, green: 0.953, blue: 0.918, alpha: 1)
        label.text = "Adding to Drop…"
        label.textAlignment = .center
        label.numberOfLines = 0
        label.font = .preferredFont(forTextStyle: .headline)
        label.textColor = UIColor(red: 0.110, green: 0.098, blue: 0.082, alpha: 1)
        label.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 24),
            label.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -24),
            label.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])
        process()
    }

    private func process() {
        let items = extensionContext?.inputItems as? [NSExtensionItem] ?? []
        let attachments = items.flatMap { $0.attachments ?? [] }
        guard !attachments.isEmpty else {
            finish("Nothing to add.")
            return
        }
        let group = DispatchGroup()
        let lock = NSLock()
        var stored = 0
        var failures = 0
        for attachment in attachments {
            group.enter()
            stage(attachment) { result in
                lock.lock()
                switch result {
                case .success: stored += 1
                case .failure: failures += 1
                }
                lock.unlock()
                group.leave()
            }
        }
        group.notify(queue: .main) { [weak self] in
            guard let self else { return }
            if stored == 0 {
                self.finish(failures > 0 ? "Couldn't add that." : "Nothing to add.")
                return
            }
            self.openApp()
        }
    }

    /// Photos and Safari both claim they can provide `public.file-url`. Loading
    /// that type fails, and stopping there is what the share sheet reports as
    /// content that couldn't be shared. Try the type they actually registered,
    /// then the next one.
    private func stage(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        let gate = OnceResult(done)
        attempt(attachment, steps: shareSteps(for: attachment), index: 0, gate: gate)
    }

    private func attempt(_ attachment: NSItemProvider, steps: [ShareStep], index: Int, gate: OnceResult) {
        guard index < steps.count else {
            gate.finish(.failure(InboxError.unavailable))
            return
        }
        let step = steps[index]
        let next = { [weak self] in
            guard let self else {
                gate.finish(.failure(InboxError.unavailable))
                return
            }
            self.attempt(attachment, steps: steps, index: index + 1, gate: gate)
        }
        let finish: (Result<Void, Error>) -> Void = { result in
            if case .success = result {
                gate.finish(result)
            } else {
                next()
            }
        }
        switch step {
        case .link:
            loadLink(attachment, done: finish)
        case .image:
            loadImage(attachment, done: finish)
        case .file:
            loadFile(attachment, done: finish)
        case .text:
            loadText(attachment, done: finish)
        case .data:
            loadData(attachment, done: finish)
        }
    }

    private func shareSteps(for attachment: NSItemProvider) -> [ShareStep] {
        let identifiers = attachment.registeredTypeIdentifiers
        let registered = identifiers.compactMap(UTType.init)
        // `hasItemConformingToTypeIdentifier` is true when a provider can try to
        // coerce, including a file URL it will not actually load. Prefer the
        // identifiers it registered. Fall back to coercion only if it registered none.
        let source: [UTType]
        if registered.isEmpty {
            source = [UTType.image, .fileURL, .url, .plainText, .text, .data].filter {
                attachment.hasItemConformingToTypeIdentifier($0.identifier)
            }
        } else {
            source = registered
        }
        func has(_ type: UTType) -> Bool {
            source.contains { $0.conforms(to: type) }
        }
        let image = has(.image)
        let file = source.contains { $0.conforms(to: .fileURL) }
        let webURL = source.contains { $0.conforms(to: .url) && !$0.conforms(to: .fileURL) }
        let text = has(.plainText) || has(.text)
        var steps: [ShareStep] = []
        if webURL && !image { steps.append(.link) }
        if image { steps.append(.image) }
        if file { steps.append(.file) }
        if webURL && image { steps.append(.link) }
        if text { steps.append(.text) }
        if steps.isEmpty { steps.append(.data) }
        return steps
    }

    private func loadLink(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        let gate = OnceResult(done)
        attachment.loadObject(ofClass: URL.self) { [weak self] object, _ in
            guard let self else {
                gate.finish(.failure(InboxError.unavailable))
                return
            }
            if let url = object as? URL {
                self.finishLink(url, done: gate.finish)
                return
            }
            attachment.loadItem(forTypeIdentifier: UTType.url.identifier, options: nil) { item, error in
                if let url = self.url(from: item) {
                    self.finishLink(url, done: gate.finish)
                    return
                }
                if let text = self.string(from: item) {
                    self.finishText(text, done: gate.finish)
                    return
                }
                gate.finish(.failure(error ?? InboxError.unavailable))
            }
        }
    }

    private func loadImage(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        let registered = attachment.registeredTypeIdentifiers.filter { UTType($0)?.conforms(to: .image) == true }
        let typeIDs = registered.isEmpty ? [UTType.image.identifier] : registered
        // Copy the original file. Decoding a UIImage in this process can be
        // killed for a large photo, which the share sheet also reports as a failure.
        let gate = OnceResult(done)
        loadImageFile(attachment, typeIDs: typeIDs, index: 0) { gate.finish($0) }
    }

    private func loadImageFile(_ attachment: NSItemProvider, typeIDs: [String], index: Int, done: @escaping (Result<Void, Error>) -> Void) {
        guard index < typeIDs.count else {
            loadImageData(attachment, typeIDs: typeIDs, index: 0, done: done)
            return
        }
        let typeID = typeIDs[index]
        attachment.loadFileRepresentation(forTypeIdentifier: typeID) { [weak self] url, _ in
            guard let self else {
                done(.failure(InboxError.unavailable))
                return
            }
            if let url {
                do {
                    try self.stageFileURL(url, suggested: attachment.suggestedName, typeIdentifier: typeID)
                    done(.success(()))
                    return
                } catch {}
            }
            self.loadImageFile(attachment, typeIDs: typeIDs, index: index + 1, done: done)
        }
    }

    private func loadImageData(_ attachment: NSItemProvider, typeIDs: [String], index: Int, done: @escaping (Result<Void, Error>) -> Void) {
        guard index < typeIDs.count else {
            loadUIImage(attachment, done: done)
            return
        }
        let typeID = typeIDs[index]
        attachment.loadDataRepresentation(forTypeIdentifier: typeID) { [weak self] data, _ in
            guard let self else {
                done(.failure(InboxError.unavailable))
                return
            }
            if let data, !data.isEmpty {
                do {
                    try self.stageBytes(data, suggested: attachment.suggestedName, typeIdentifier: typeID)
                    done(.success(()))
                    return
                } catch {}
            }
            self.loadImageData(attachment, typeIDs: typeIDs, index: index + 1, done: done)
        }
    }

    private func loadUIImage(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        attachment.loadObject(ofClass: UIImage.self) { [weak self] object, error in
            guard let image = object as? UIImage else {
                done(.failure(error ?? InboxError.unavailable))
                return
            }
            let encode = {
                let data = image.pngData() ?? image.jpegData(compressionQuality: 0.9)
                guard let self, let data, !data.isEmpty else {
                    done(.failure(InboxError.unavailable))
                    return
                }
                let typeID = data.count >= 2 && data[0] == 0xFF && data[1] == 0xD8 ? UTType.jpeg.identifier : UTType.png.identifier
                do {
                    try self.stageBytes(data, suggested: attachment.suggestedName, typeIdentifier: typeID)
                    done(.success(()))
                } catch {
                    done(.failure(error))
                }
            }
            if Thread.isMainThread {
                encode()
            } else {
                DispatchQueue.main.async(execute: encode)
            }
        }
    }

    private func loadFile(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        let gate = OnceResult(done)
        attachment.loadFileRepresentation(forTypeIdentifier: UTType.fileURL.identifier) { [weak self] url, _ in
            if let self, let url {
                do {
                    try self.stageFileURL(url, suggested: attachment.suggestedName, typeIdentifier: nil)
                    gate.finish(.success(()))
                    return
                } catch {}
            }
            attachment.loadObject(ofClass: URL.self) { object, error in
                guard let self, let url = object as? URL, url.isFileURL else {
                    gate.finish(.failure(error ?? InboxError.unavailable))
                    return
                }
                do {
                    try self.stageFileURL(url, suggested: attachment.suggestedName, typeIdentifier: nil)
                    gate.finish(.success(()))
                } catch {
                    gate.finish(.failure(error))
                }
            }
        }
    }

    private func loadText(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        let gate = OnceResult(done)
        let typeID = attachment.registeredTypeIdentifiers.first { id in
            guard let type = UTType(id) else { return false }
            return type.conforms(to: .plainText) || type.conforms(to: .text)
        } ?? UTType.plainText.identifier
        attachment.loadObject(ofClass: String.self) { [weak self] object, _ in
            guard let self else {
                gate.finish(.failure(InboxError.unavailable))
                return
            }
            if let text = object as? String {
                self.finishText(text, done: gate.finish)
                return
            }
            attachment.loadItem(forTypeIdentifier: typeID, options: nil) { item, error in
                if let text = self.string(from: item) {
                    self.finishText(text, done: gate.finish)
                    return
                }
                gate.finish(.failure(error ?? InboxError.unavailable))
            }
        }
    }

    private func loadData(_ attachment: NSItemProvider, done: @escaping (Result<Void, Error>) -> Void) {
        let gate = OnceResult(done)
        let typeID = attachment.registeredTypeIdentifiers.first ?? UTType.data.identifier
        attachment.loadFileRepresentation(forTypeIdentifier: typeID) { [weak self] url, error in
            if let self, let url {
                do {
                    try self.stageFileURL(url, suggested: attachment.suggestedName, typeIdentifier: typeID)
                    gate.finish(.success(()))
                    return
                } catch {}
            }
            if typeID == UTType.data.identifier {
                gate.finish(.failure(error ?? InboxError.unavailable))
                return
            }
            attachment.loadFileRepresentation(forTypeIdentifier: UTType.data.identifier) { url, error in
                guard let self, let url else {
                    gate.finish(.failure(error ?? InboxError.unavailable))
                    return
                }
                do {
                    try self.stageFileURL(url, suggested: attachment.suggestedName, typeIdentifier: UTType.data.identifier)
                    gate.finish(.success(()))
                } catch {
                    gate.finish(.failure(error))
                }
            }
        }
    }

    private func finishLink(_ url: URL, done: @escaping (Result<Void, Error>) -> Void) {
        if url.isFileURL {
            do {
                try stageFileURL(url, suggested: nil, typeIdentifier: nil)
                done(.success(()))
            } catch {
                done(.failure(error))
            }
            return
        }
        finishText(url.absoluteString, done: done)
    }

    private func finishText(_ text: String, done: @escaping (Result<Void, Error>) -> Void) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            done(.failure(InboxError.unavailable))
            return
        }
        do {
            try DropInbox.stage(kind: "text", name: "", mime: "text/plain", body: Data(trimmed.utf8))
            done(.success(()))
        } catch {
            done(.failure(error))
        }
    }

    private func stageFileURL(_ url: URL, suggested: String?, typeIdentifier: String?) throws {
        let accessed = url.startAccessingSecurityScopedResource()
        defer {
            if accessed { url.stopAccessingSecurityScopedResource() }
        }
        var isDirectory: ObjCBool = false
        if FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory), isDirectory.boolValue {
            throw InboxError.unavailable
        }
        let name = fileName(suggested: suggested, url: url, typeIdentifier: typeIdentifier)
        try DropInbox.stageFile(name: name, mime: mimeFor(name, typeIdentifier: typeIdentifier), from: url)
    }

    private func stageBytes(_ data: Data, suggested: String?, typeIdentifier: String) throws {
        if data.isEmpty { throw InboxError.unavailable }
        let name = fileName(suggested: suggested, url: nil, typeIdentifier: typeIdentifier)
        try DropInbox.stage(kind: "file", name: name, mime: mimeFor(name, typeIdentifier: typeIdentifier), body: data)
    }

    private func fileName(suggested: String?, url: URL?, typeIdentifier: String?) -> String {
        if let suggested {
            let trimmed = suggested.trimmingCharacters(in: .whitespacesAndNewlines)
            if (trimmed as NSString).pathExtension.isEmpty == false { return trimmed }
        }
        if let url {
            let last = url.lastPathComponent
            if (last as NSString).pathExtension.isEmpty == false { return last }
        }
        let type = typeIdentifier.flatMap(UTType.init) ?? .data
        let ext = type.preferredFilenameExtension ?? "bin"
        let base: String
        if let suggested {
            let trimmed = suggested.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                base = trimmed
            } else {
                base = type.conforms(to: .image) ? "image" : "file"
            }
        } else {
            base = type.conforms(to: .image) ? "image" : "file"
        }
        if (base as NSString).pathExtension.isEmpty {
            return "\(base).\(ext)"
        }
        return base
    }

    private func url(from item: NSSecureCoding?) -> URL? {
        if let url = item as? URL { return url }
        if let text = string(from: item)?.trimmingCharacters(in: .whitespacesAndNewlines),
           let url = URL(string: text), url.scheme != nil {
            return url
        }
        guard let data = item as? Data else { return nil }
        var format = PropertyListSerialization.PropertyListFormat.xml
        guard let plist = try? PropertyListSerialization.propertyList(from: data, options: [], format: &format) else {
            return nil
        }
        if let url = plist as? URL { return url }
        if let text = plist as? String, let url = URL(string: text), url.scheme != nil { return url }
        if let dict = plist as? [String: Any] {
            for key in ["URL", "url", "WebPageURL"] {
                if let url = dict[key] as? URL { return url }
                if let text = dict[key] as? String, let url = URL(string: text), url.scheme != nil { return url }
            }
        }
        return nil
    }

    private func string(from item: NSSecureCoding?) -> String? {
        if let text = item as? String { return text }
        if let text = item as? NSAttributedString { return text.string }
        if let data = item as? Data { return String(data: data, encoding: .utf8) }
        return nil
    }

    private func openApp() {
        guard let url = URL(string: "dropclipboard://inbox") else {
            finish("Added. Open Drop to encrypt it.")
            return
        }
        extensionContext?.open(url, completionHandler: { [weak self] opened in
            DispatchQueue.main.async {
                if opened {
                    self?.extensionContext?.completeRequest(returningItems: nil)
                } else {
                    self?.finish("Added. Open Drop to encrypt it.")
                }
            }
        })
    }

    private func finish(_ message: String) {
        label.text = message
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { [weak self] in
            self?.extensionContext?.completeRequest(returningItems: nil)
        }
    }
}

private func mimeFor(_ name: String, typeIdentifier: String? = nil) -> String {
    switch (name as NSString).pathExtension.lowercased() {
    case "png": return "image/png"
    case "jpg", "jpeg": return "image/jpeg"
    case "gif": return "image/gif"
    case "webp": return "image/webp"
    case "svg": return "image/svg+xml"
    case "txt": return "text/plain"
    case "heic": return "image/heic"
    case "pdf": return "application/pdf"
    case "zip": return "application/zip"
    default:
        if let typeIdentifier, let mime = UTType(typeIdentifier)?.preferredMIMEType {
            return mime
        }
        return "application/octet-stream"
    }
}

private enum ShareStep {
    case link
    case image
    case file
    case text
    case data
}

/// Load callbacks from an item provider can arrive twice. Staging twice would
/// upload the same share two times, and advancing the fallback twice would
/// drop the completion the share sheet is waiting on.
private final class OnceResult {
    private let lock = NSLock()
    private var fired = false
    private let body: (Result<Void, Error>) -> Void

    init(_ body: @escaping (Result<Void, Error>) -> Void) {
        self.body = body
    }

    func finish(_ result: Result<Void, Error>) {
        lock.lock()
        if fired {
            lock.unlock()
            return
        }
        fired = true
        lock.unlock()
        body(result)
    }
}
