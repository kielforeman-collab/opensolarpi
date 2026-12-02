import WidgetKit
import SwiftUI

struct OpenSolarSnapshot: Codable {
    let siteName: String
    let pvPowerW: Double
    let loadPowerW: Double
    let gridPowerW: Double
    let batteryPowerW: Double
    let batterySocPct: Double
    let updatedAtIso: String
}

struct OpenSolarEntry: TimelineEntry {
    let date: Date
    let snapshot: OpenSolarSnapshot
}

struct OpenSolarProvider: TimelineProvider {
    private let suiteName = "group.org.opensolarpi.app"
    private let key = "opensolar_widget_snapshot"

    func placeholder(in context: Context) -> OpenSolarEntry {
        OpenSolarEntry(
            date: Date(),
            snapshot: OpenSolarSnapshot(
                siteName: "Home Solar",
                pvPowerW: 5420,
                loadPowerW: 1850,
                gridPowerW: -410,
                batteryPowerW: 3160,
                batterySocPct: 84,
                updatedAtIso: ""
            )
        )
    }

    func getSnapshot(in context: Context, completion: @escaping (OpenSolarEntry) -> Void) {
        completion(loadEntry())
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<OpenSolarEntry>) -> Void) {
        let entry = loadEntry()
        let nextRefresh = Calendar.current.date(byAdding: .minute, value: 5, to: Date()) ?? Date()
        completion(Timeline(entries: [entry], policy: .after(nextRefresh)))
    }

    private func loadEntry() -> OpenSolarEntry {
        if let defaults = UserDefaults(suiteName: suiteName),
           let raw = defaults.string(forKey: key),
           let data = raw.data(using: .utf8),
           let decoded = try? JSONDecoder().decode(OpenSolarSnapshot.self, from: data) {
            return OpenSolarEntry(date: Date(), snapshot: decoded)
        }
        return placeholder(in: Context())
    }
}

struct OpenSolarWidgetEntryView: View {
    var entry: OpenSolarProvider.Entry

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(entry.snapshot.siteName)
                    .font(.caption.bold())
                    .lineLimit(1)
                Spacer()
                Text("\(Int(entry.snapshot.batterySocPct.rounded()))%")
                    .font(.caption.monospacedDigit().bold())
                    .foregroundColor(.green)
            }
            Divider()
            HStack {
                VStack(alignment: .leading) {
                    Text("SOLAR").font(.caption2).foregroundColor(.secondary)
                    Text(formatWatts(entry.snapshot.pvPowerW)).font(.headline.monospacedDigit()).foregroundColor(.orange)
                }
                Spacer()
                VStack(alignment: .trailing) {
                    Text("LOAD").font(.caption2).foregroundColor(.secondary)
                    Text(formatWatts(entry.snapshot.loadPowerW)).font(.headline.monospacedDigit()).foregroundColor(.blue)
                }
            }
            Text("Grid: \(formatWatts(entry.snapshot.gridPowerW))")
                .font(.caption2.monospacedDigit())
                .foregroundColor(.secondary)
        }
        .padding(12)
    }

    private func formatWatts(_ w: Double) -> String {
        if abs(w) >= 1000 {
            return String(format: "%.1f kW", w / 1000.0)
        }
        return "\(Int(w.rounded())) W"
    }
}

@main
struct OpenSolarWidget: Widget {
    let kind: String = "OpenSolarWidget"

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: OpenSolarProvider()) { entry in
            OpenSolarWidgetEntryView(entry: entry)
        }
        .configurationDisplayName("OpenSolarPi Live")
        .description("Live PV generation, house load, grid flow, and battery SOC.")
        .supportedFamilies([.systemSmall, .systemMedium])
    }
}
