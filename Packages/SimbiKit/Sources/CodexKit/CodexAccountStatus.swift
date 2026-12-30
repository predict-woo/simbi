import Foundation

/// The signed-in Codex account and its remaining usage, read from the
/// app-server (`account/read` + `account/rateLimits/read`; shapes verified
/// by live probe on 2026-08-12). Parsing is
/// resilient the same way `CodexModels.list` is: missing fields degrade to
/// nil/empty, they never throw.
public struct CodexAccountStatus: Equatable, Sendable {
    public struct Account: Equatable, Sendable {
        public let email: String?
        public let planType: String?

        public init(email: String?, planType: String?) {
            self.email = email
            self.planType = planType
        }
    }

    /// One window (`primary` or `secondary`, typically 5-hour and weekly) of
    /// one entry in `rateLimitsByLimitId`: the main "codex" limit or a
    /// per-model one.
    public struct RateLimitWindow: Equatable, Sendable, Identifiable {
        public var id: String { "\(limitId) \(windowDurationMins ?? 0)" }
        public let limitId: String
        public let displayName: String
        public let usedPercent: Double
        public let windowDurationMins: Int?
        public let resetsAt: Date?

        public init(
            limitId: String, displayName: String, usedPercent: Double,
            windowDurationMins: Int?, resetsAt: Date?
        ) {
            self.limitId = limitId
            self.displayName = displayName
            self.usedPercent = usedPercent
            self.windowDurationMins = windowDurationMins
            self.resetsAt = resetsAt
        }

        /// "weekly" / "5-hour" style label for the window length.
        public var windowLabel: String? {
            guard let mins = windowDurationMins else { return nil }
            if mins == 10080 { return "weekly" }
            return "\(mins / 60)-hour"
        }
    }

    public let account: Account?
    public let limits: [RateLimitWindow]
    public let resetCreditsAvailable: Int

    public init(account: Account?, limits: [RateLimitWindow], resetCreditsAvailable: Int) {
        self.account = account
        self.limits = limits
        self.resetCreditsAvailable = resetCreditsAvailable
    }

    /// Both requests over the shared app-server client.
    public static func fetch(client: any CodexServer) async throws -> CodexAccountStatus {
        let account = try await fetchAccount(client: client)
        let limitsData = try await client.request(method: "account/rateLimits/read", params: [:])
        let parsed = parseRateLimits(limitsData)
        return CodexAccountStatus(
            account: account,
            limits: parsed.limits,
            resetCreditsAvailable: parsed.resetCreditsAvailable)
    }

    public static func fetchAccount(client: any CodexServer) async throws -> Account? {
        parseAccount(try await client.request(method: "account/read", params: [:]))
    }

    static func parseAccount(_ data: Data) -> Account? {
        let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        guard let account = root?["account"] as? [String: Any] else { return nil }
        return Account(
            email: account["email"] as? String,
            planType: account["planType"] as? String)
    }

    static func parseRateLimits(
        _ data: Data
    ) -> (limits: [RateLimitWindow], resetCreditsAvailable: Int) {
        guard let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else { return ([], 0) }
        // The by-id map carries every limit (main + per-model); the bare
        // `rateLimits` object is the main limit only, kept as fallback.
        let entries: [[String: Any]]
        if let byId = root["rateLimitsByLimitId"] as? [String: [String: Any]] {
            entries = Array(byId.values)
        } else if let single = root["rateLimits"] as? [String: Any] {
            entries = [single]
        } else {
            entries = []
        }
        let limits = entries.flatMap(windows(from:))
            // The main "codex" limit leads; per-model limits follow by name,
            // each with its shortest window first.
            .sorted { a, b in
                if (a.limitId == "codex") != (b.limitId == "codex") { return a.limitId == "codex" }
                if a.displayName != b.displayName { return a.displayName < b.displayName }
                return (a.windowDurationMins ?? 0) < (b.windowDurationMins ?? 0)
            }
        let credits = root["rateLimitResetCredits"] as? [String: Any]
        return (limits, credits?["availableCount"] as? Int ?? 0)
    }

    private static func windows(from entry: [String: Any]) -> [RateLimitWindow] {
        guard let limitId = entry["limitId"] as? String else { return [] }
        let displayName =
            entry["limitName"] as? String ?? (limitId == "codex" ? "Codex" : limitId)
        return ["primary", "secondary"].compactMap { key in
            guard let window = entry[key] as? [String: Any],
                let usedPercent = (window["usedPercent"] as? NSNumber)?.doubleValue
            else { return nil }
            return RateLimitWindow(
                limitId: limitId, displayName: displayName, usedPercent: usedPercent,
                windowDurationMins: (window["windowDurationMins"] as? NSNumber)?.intValue,
                resetsAt: (window["resetsAt"] as? NSNumber)
                    .map { Date(timeIntervalSince1970: $0.doubleValue) })
        }
    }
}
