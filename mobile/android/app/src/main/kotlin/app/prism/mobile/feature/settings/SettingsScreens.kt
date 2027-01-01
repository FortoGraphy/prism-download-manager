package app.prism.mobile.feature.settings

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.Screens

/**
 * Settings, drawn from the core's `settings_schema`. `settings` with `at` ("network", a section
 * or a path) goes right to that place; the rest are its own screens and sheets.
 */
fun Screens.settingsScreens() {
    add("settings", Kind.List, empty = { FirstSection() }) { route -> SettingsScreen(route["at"]) }
    add(SECTION, Kind.Page) { route -> SectionScreen(route["id"].orEmpty(), route["at"]) }
    add(CHOOSE, Kind.Sheet) { route -> ChooseSheet(route["path"].orEmpty()) }
    add(EDIT, Kind.Sheet) { route -> EditSheet(route["path"].orEmpty()) }
    add(SOUND, Kind.Sheet) { route -> SoundSheet(route["path"].orEmpty()) }
    add(COLOUR, Kind.Sheet) { ColourSheet() }
    // Queues and their schedules are one thing seen from two sides.
    add("queues", Kind.Page) { QueuesScreen(schedule = false) }
    add("scheduler", Kind.Page) { QueuesScreen(schedule = true) }
    add(QUEUE, Kind.Page) { route -> QueueScreen(route["id"].orEmpty()) }
    add(QUEUE_NEW, Kind.Sheet) { NewQueueSheet() }
    add(TIME, Kind.Sheet) { route -> TimeSheet(route["id"].orEmpty(), route["stop"] != null) }
    add(DATE, Kind.Sheet) { route -> DateSheet(route["id"].orEmpty()) }
    add(RATE, Kind.Sheet) { route -> QueueRateSheet(route["id"].orEmpty()) }
    add("categories", Kind.Page) { CategoriesScreen() }
    // Without an `id` a new one.
    add(CATEGORY, Kind.Sheet) { route -> CategorySheet(route["id"]) }
    add("statistics", Kind.Page) { StatisticsScreen() }
    add(HIDDEN_SITES, Kind.Sheet) { HiddenSitesSheet() }
    add("diagnostics", Kind.Page) { DiagnosticsScreen() }
    add(REPORT, Kind.Sheet) { ReportSheet() }
    add("models", Kind.Page) { ModelsScreen() }
    add("model", Kind.Sheet) { route -> ModelSheet(route["source"].orEmpty()) }
    add("licences", Kind.Page) { LicencesScreen() }
    add(LICENCE, Kind.Page) { route -> LicenceScreen(route["name"].orEmpty()) }
}
