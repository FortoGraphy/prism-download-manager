package app.prism.mobile.feature.onboarding

import app.prism.mobile.nav.Kind
import app.prism.mobile.nav.INTRO
import app.prism.mobile.nav.Screens
import app.prism.mobile.nav.Tab

/** The three first steps, shown until the setting `onboardingDone` is on, and again from Settings; and what a tab is for, when it is tapped first. */
fun Screens.onboardingScreens() {
    add(WELCOME, Kind.Full) { WelcomeScreen() }
    add(INTRO, Kind.Full) { route -> Intro.of(Tab.valueOf(route["of"].orEmpty()))?.let { IntroScreen(it) } }
}

internal const val WELCOME = "welcome"
