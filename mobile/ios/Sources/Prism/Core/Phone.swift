import Foundation
import UIKit

/// What the device Prism runs on is called.
enum Phone {
    /// "iPhone" or "iPad", for sentences about it.
    static var kind: String { UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone" }

    /// "iPhone 16 Pro", or its identifier when it is newer than this list. For reports and for the other
    /// devices in Prism Send; the system itself only says "iPhone".
    static let model: String = name(identifier)

    /// "iPhone17,1".
    private static var identifier: String {
        if let simulated = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return simulated }
        var info = utsname()
        guard uname(&info) == 0 else { return UIDevice.current.model }
        return withUnsafeBytes(of: &info.machine) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
    }

    nonisolated static func name(_ identifier: String) -> String {
        let p = identifier.split(separator: ",", omittingEmptySubsequences: false)
        guard p.count == 2, let n = Int(p[1]) else { return identifier }
        return names[String(p[0])]?.first { $0.0.contains(n) }?.1 ?? identifier
    }

    /// Every one that can have iOS 17. The numbers after the comma are its variants.
    nonisolated private static let names: [String: [([Int], String)]] = [
        "iPhone11": [([2], "iPhone XS"), ([4, 6], "iPhone XS Max"), ([8], "iPhone XR")],
        "iPhone12": [([1], "iPhone 11"), ([3], "iPhone 11 Pro"), ([5], "iPhone 11 Pro Max"), ([8], "iPhone SE (2nd generation)")],
        "iPhone13": [([1], "iPhone 12 mini"), ([2], "iPhone 12"), ([3], "iPhone 12 Pro"), ([4], "iPhone 12 Pro Max")],
        "iPhone14": [
            ([2], "iPhone 13 Pro"), ([3], "iPhone 13 Pro Max"), ([4], "iPhone 13 mini"), ([5], "iPhone 13"), ([6], "iPhone SE (3rd generation)"), ([7], "iPhone 14"),
            ([8], "iPhone 14 Plus"),
        ],
        "iPhone15": [([2], "iPhone 14 Pro"), ([3], "iPhone 14 Pro Max"), ([4], "iPhone 15"), ([5], "iPhone 15 Plus")],
        "iPhone16": [([1], "iPhone 15 Pro"), ([2], "iPhone 15 Pro Max")],
        "iPhone17": [([1], "iPhone 16 Pro"), ([2], "iPhone 16 Pro Max"), ([3], "iPhone 16"), ([4], "iPhone 16 Plus"), ([5], "iPhone 16e")],
        "iPhone18": [([1], "iPhone 17 Pro"), ([2], "iPhone 17 Pro Max"), ([3], "iPhone 17"), ([4], "iPhone Air"), ([5], "iPhone 17e")],
        "iPhone19": [([2], "iPhone 18 Pro"), ([3, 7], "iPhone 18 Pro Max"), ([4], "iPhone Duo")],
        "iPad7": [
            ([1, 2], "iPad Pro 12.9-inch (2nd generation)"), ([3, 4], "iPad Pro 10.5-inch"), ([5, 6], "iPad (6th generation)"), ([11, 12], "iPad (7th generation)"),
        ],
        "iPad8": [
            ([1, 2, 3, 4], "iPad Pro 11-inch (1st generation)"), ([5, 6, 7, 8], "iPad Pro 12.9-inch (3rd generation)"), ([9, 10], "iPad Pro 11-inch (2nd generation)"),
            ([11, 12], "iPad Pro 12.9-inch (4th generation)"),
        ],
        "iPad11": [([1, 2], "iPad mini (5th generation)"), ([3, 4], "iPad Air (3rd generation)"), ([6, 7], "iPad (8th generation)")],
        "iPad12": [([1, 2], "iPad (9th generation)")],
        "iPad13": [
            ([1, 2], "iPad Air (4th generation)"), ([4, 5, 6, 7], "iPad Pro 11-inch (3rd generation)"), ([8, 9, 10, 11], "iPad Pro 12.9-inch (5th generation)"),
            ([16, 17], "iPad Air (5th generation)"), ([18, 19], "iPad (10th generation)"),
        ],
        "iPad14": [
            ([1, 2], "iPad mini (6th generation)"), ([3, 4], "iPad Pro 11-inch (4th generation)"), ([5, 6], "iPad Pro 12.9-inch (6th generation)"),
            ([8, 9], "iPad Air 11-inch (M2)"), ([10, 11], "iPad Air 13-inch (M2)"),
        ],
        "iPad15": [([3, 4], "iPad Air 11-inch (M3)"), ([5, 6], "iPad Air 13-inch (M3)"), ([7, 8], "iPad (A16)")],
        "iPad16": [
            ([1, 2], "iPad mini (A17 Pro)"), ([3, 4], "iPad Pro 11-inch (M4)"), ([5, 6], "iPad Pro 13-inch (M4)"), ([8, 9], "iPad Air 11-inch (M4)"),
            ([10, 11], "iPad Air 13-inch (M4)"),
        ],
        "iPad17": [([1, 2], "iPad Pro 11-inch (M5)"), ([3, 4], "iPad Pro 13-inch (M5)")],
    ]
}
