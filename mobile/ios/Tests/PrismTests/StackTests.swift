import PrismCore
import PrismShared
import SwiftUI
@testable import Prism
import XCTest

/// The main thread of an iPhone has a stack of 1 MB. Views are values: what they hold, and all that is
/// written straight into their body, is copied there many times while a screen is made. When each kept
/// all the colours (2 KB), opening a video ended Prism.
@MainActor
final class StackTests: XCTestCase {
    /// Every view of the app that has no parameters. A new screen belongs here too.
    private let views: [any View.Type] = [
        RouteView.self, SheetHost.self, SheetView.self, CoverView.self, MobileLine.self, Root.self, Shell.self, EdgeSwipe.self,
        BottomBar.self, ProgressRing.self, AddButton.self,
        ActionButton.self, IconButton.self, IconPlate.self, Chip.self, ValueSlider.self, CheckMark.self, Field.self, SearchField.self, PrismGlass.self,
        DownloadsHero.self, HeroRow.self, HeroStrip.self, LimitMenu.self, ScrolledAway.self, MainActionButton.self, Backdrop.self, EdgeVeil.self, MenuItem.self,
        MenuChoice.self, NoticeBar.self, OpenShares.self, Chevron.self, IconTile.self, Hairline.self, InsetLine.self, StatusLabel.self, ProgressBeam.self,
        EmptyState.self, ProblemState.self, SkeletonRows.self, Thumbnail.self,
        AddressEditor.self, SiteTile.self, AddressBar.self, TabsButton.self, HintBar.self, FindsBar.self, BrowserSheet.self, BrowserScreen.self, TopEdge.self,
        LibraryPanel.self, ClearBrowsingPanel.self, ErrorPage.self, CrashPage.self, PrivateCover.self, AskCard.self, StartPage.self, TubeCard.self, TubeSign.self, AccountPanel.self, AccountButton.self, PartHeader.self, BookmarkMenu.self,
        TabGrid.self,
        AddFormView.self, AddFormFooter.self, StartButtons.self, FolderRow.self, ValueRow.self, RowLine.self, SwitchRow.self, PickedLine.self, FileFormView.self,
        ZipPanel.self, GrabFormView.self, LinksFormView.self, PatternForm.self, ListForm.self, ModelFormView.self, ModelSearch.self, QualityPrism.self,
        TorrentFormView.self, ItemLine.self, VideoFormView.self,
        AddPanel.self, AskPanel.self, DownloadRow.self, ItemRow.self, PickedBar.self, DownloadsScreen.self, HomeHeader.self, Beginnings.self, FileTreeView.self,
        FolderPanel.self, MovePanel.self, ClipboardCard.self, ListNoticeCard.self, AnnouncementCard.self, SpeedGraph.self, FileMap.self,
        DeletePanel.self, AgainPanel.self, RenamePanel.self, NotePanel.self, AddressPanel.self, SignInPanel.self, ArchivePasswordPanel.self, QueuePanel.self,
        CategoryPanel.self, LimitPanel.self, ItemPanel.self, ConvertPanel.self, ShrinkPanel.self, MediaJobRow.self, Note.self, OverBar.self, SlipBar.self, StageButton.self,
        StageIcon.self, AllDownloads.self, ItemMenu.self, RemoveItems.self, FileChanges.self, FactsLine.self, RepairButton.self, DeedTile.self, DeedFace.self, FilesOfKind.self,
        FileSheet.self, FilesScreen.self, FileRow.self, FolderScreen.self, PictureScreen.self, FileThumb.self,
        OnboardingScreen.self, ShareDemo.self,
        MiniPlayer.self, MusicTile.self, PlayerQueuePanel.self, RoundButton.self, EdgeButton.self, EdgePlate.self, PlayButtons.self, TopButtons.self, TimeRow.self,
        PlayerOptions.self, PlayerScreen.self, PlayerPage.self, QueueRow.self, RouteButton.self, PlayerView.self, Poster.self, SeekBar.self, TroubleView.self,
        CodeGlyph.self, Radar.self, Scanner.self, DevicePanel.self, DeviceAddressPanel.self, RenameDevicePanel.self, CodePanel.self, HistoryPanel.self, RecordPanel.self,
        SendScreen.self, RecordRow.self,
        AccentRow.self, CategoriesScreen.self, DiagnosticsScreen.self, LicencesScreen.self, ModelsScreen.self, ModelPanel.self, QueuesScreen.self, ActionRow.self,
        MadePanel.self, TextPanel.self, NumberPanel.self, RatePanel.self, TagsPanel.self, Tag.self, SettingGroup.self, SettingRule.self, SettingName.self,
        SettingRow.self, GoRow.self, ValueText.self, SettingsScreen.self, SettingTitle.self, SettingsPart.self, SettingsExtraScreen.self, SoundRow.self,
        StatisticsScreen.self, StorageScreen.self,
        WebPicture.self, TubeThumb.self, TubeAvatar.self, TubeVideoCard.self, TubeVideoRow.self, TubeStoredRow.self, TubeSongRow.self, TubeChannelRow.self,
        TubePlaylistRow.self, TubeStack.self, TubeFollowButton.self, TubeVideoMenu.self, TubeMusicPart.self, TubePlaylistsPart.self, TubeNamePanel.self,
        TubeAddPanel.self, TubeHistoryPart.self, TubeDownloadedPart.self, TubeSubscriptionsView.self, TubeOwnListView.self, TubeListButtons.self, TubeAccountView.self,
        TubeItems.self, TubeItemView.self, TubeChannelView.self, TubeArtistView.self, TubeListView.self, TubeMoreText.self, TubeScreen.self, TubeSearchPlate.self,
        TubeNotice.self, TubeNewPart.self, TubeFeedGrid.self, TubeWelcome.self, TubeShelfRow.self, TubeShelfCard.self, TubeStartedCard.self, TubeSkeleton.self,
        TubeShelfView.self, TubeSearchPage.self, WatchPage.self, TubeDownloadPanel.self, TubeCommentsPanel.self,
    ]

    func testThemeIsAReference() {
        XCTAssertLessThanOrEqual(MemoryLayout<PrismShared.Theme>.size, 16)
    }

    func testViewsAreSmall() {
        for view in views { measure(view) }
        measure(PlayerStage<EmptyView, EmptyView>.self)
        measure(MusicPage<EmptyView>.self)
        measure(Screen<EmptyView, EmptyView>.self)
        measure(Panel<EmptyView, EmptyView>.self)
        measure(Card<EmptyView>.self)
        XCTAssertLessThanOrEqual(MemoryLayout<LookModifier>.size, 1024)
    }

    /// The biggest of what stands under each other on the deepest screens, as far as our own code goes.
    /// What SwiftUI adds is measured on the running app (`StackMark`, tools/walk.py).
    func testTheDeepestScreens() {
        func sum(_ chain: [any View.Type]) -> Int { chain.reduce(0) { $0 + Self.both($1) } }
        let chains: [String: [any View.Type]] = [
            "the player": [Root.self, Shell.self, PlayerScreen.self, PlayerPage.self, PlayerView.self],
            "a video in Tube": [Root.self, Shell.self, BrowserScreen.self, TubeScreen.self, WatchPage.self],
            "a part of Settings": [Root.self, Shell.self, RouteView.self, SettingsPart.self],
            "the detail over the list": [Root.self, Shell.self, DownloadsScreen.self, SheetHost.self, SheetView.self, ItemPanel.self],
            "a new download": [Root.self, Shell.self, DownloadsScreen.self, SheetHost.self, SheetView.self, AddPanel.self],
        ]
        for (name, chain) in chains {
            print("chain \(name): \(sum(chain))")
            XCTAssertLessThanOrEqual(sum(chain), 16 << 10, name)
        }
    }

    /// What is written into the page of a video isn't a part of the page's value.
    func testThePageKeepsClosures() {
        struct Big: View {
            let words: (PrismShared.Theme, Item?, Item?, Item?) = (PrismShared.Theme(dark: true), nil, nil, nil)
            var body: some View { EmptyView() }
        }
        XCTAssertGreaterThan(MemoryLayout<Big>.size, 1024)
        XCTAssertEqual(MemoryLayout<PlayerStage<Big, Big>>.size, MemoryLayout<PlayerStage<EmptyView, EmptyView>>.size)
        XCTAssertEqual(MemoryLayout<MusicPage<Big>>.size, MemoryLayout<MusicPage<EmptyView>>.size)
        XCTAssertLessThanOrEqual(MemoryLayout<Held<Item>>.size, 8)
    }

    func testHeldComparesWhatItHolds() {
        XCTAssertEqual(Held(wrappedValue: "a"), Held(wrappedValue: "a"))
        XCTAssertNotEqual(Held(wrappedValue: "a"), Held(wrappedValue: "b"))
    }

    private static func both<V: View>(_: V.Type) -> Int { MemoryLayout<V>.size + MemoryLayout<V.Body>.size }

    private func measure<V: View>(_ type: V.Type, line: UInt = #line) {
        let own = MemoryLayout<V>.size, body = MemoryLayout<V.Body>.size
        print("size \(type): \(own), body \(body)")
        XCTAssertLessThanOrEqual(own, 1024, "\(type)", line: line)
        XCTAssertLessThanOrEqual(body, 8 << 10, "the body of \(type): put its big parts into Part { … }", line: line)
    }
}
