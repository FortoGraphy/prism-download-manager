package app.prism.mobile.feature.send

import androidx.compose.runtime.LaunchedEffect
import app.prism.mobile.LocalApp
import app.prism.mobile.feature.files.Handful
import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.LocalNav
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab

/** Prism Send: devices nearby, sending and receiving. */
fun Screens.sendScreens() {
    add("send", Kind.List) { SendScreen() }
    // Files from the list of downloads or from Files (`paths` from [Handful]): the screen asks who should get them.
    add("sendTo", Kind.Sheet) { route ->
        val app = LocalApp.current
        val nav = LocalNav.current
        LaunchedEffect(route) {
            app.send.offer.value = Handful.get(route["paths"])
            nav.closeSheets()
            nav.open(Tab.Send)
        }
    }
    add("send.device", Kind.Sheet) { DeviceSheet(it["id"].orEmpty()) }
    add("send.what", Kind.Sheet) { WhatSheet() }
    add("send.find", Kind.Sheet) { FindSheet() }
    add("send.text", Kind.Sheet) { TextSheet(it["id"].orEmpty()) }
    add("send.mine", Kind.Sheet) { MineSheet(it["id"]) }
    add("send.address", Kind.Sheet) { AddressSheet(it["address"].orEmpty()) }
    add("send.name", Kind.Sheet) { NameSheet() }
    add("send.code", Kind.Sheet) { CodeSheet(it["scan"] != null) }
    add("send.history", Kind.Sheet) { HistorySheet() }
    add("send.record", Kind.Sheet) { RecordSheet(it["id"].orEmpty()) }
}
