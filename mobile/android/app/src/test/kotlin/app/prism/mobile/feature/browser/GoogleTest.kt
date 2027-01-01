package app.prism.mobile.feature.browser

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GoogleTest {
    @Test fun ofCookiesOnlyTheirNamesAreLeft() {
        assertEquals(listOf("VISITOR_INFO1_LIVE", "LOGIN_INFO", "PREF"), Google.names("https://m.youtube.com/") { "VISITOR_INFO1_LIVE=a=b; LOGIN_INFO=secret:x; PREF=f6=40" })
        assertEquals(emptyList<String>(), Google.names("https://m.youtube.com/") { null })
        assertEquals(emptyList<String>(), Google.names("https://m.youtube.com/") { error("no web view") })
        assertFalse("a value is no name", "LOGIN_INFO" in Google.names("https://m.youtube.com/") { "a=LOGIN_INFO; b=; LOGIN_INFO=1" }.dropLast(1))
    }

    @Test fun onlyTheSitesOfTheAccountAreItsOwn() {
        for (host in listOf("youtube.com", "m.youtube.com", "accounts.google.com", "google.cz", "www.google.co.uk", "accounts.google.com.br", "GOOGLE.com")) assertTrue(host, Google.owns(host))
        for (host in listOf("", "notyoutube.com", "youtube.com.example", "google.example.com", "google.evil", "mygoogle.com", "google", "youtu.be", "blog.google", "google.co.example")) assertFalse(host, Google.owns(host))
    }

    @Test fun theSignInIsGooglesOwnPage() = assertEquals(Google.SIGN_IN_HOST, Addresses.host(Google.SIGN_IN))
}
