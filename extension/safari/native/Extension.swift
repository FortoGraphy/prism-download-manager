import SafariServices

final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
    func beginRequest(with context: NSExtensionContext) {
        let item = context.inputItems.first as? NSExtensionItem
        let message = item?.userInfo?[SFExtensionMessageKey] as? Object ?? [:]
        DispatchQueue.global(qos: .userInitiated).async {
            let result = SafariBridge().handle(message)
            let reply = NSExtensionItem()
            reply.userInfo = [SFExtensionMessageKey: result.dictionary]
            context.completeRequest(returningItems: [reply], completionHandler: nil)
        }
    }
}
