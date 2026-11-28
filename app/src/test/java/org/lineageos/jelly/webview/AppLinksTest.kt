/*
 * SPDX-FileCopyrightText: Jelly Holo contributors
 * SPDX-License-Identifier: Apache-2.0
 */

package org.lineageos.jelly.webview

import org.junit.Assert.assertEquals
import org.junit.Test
import org.lineageos.jelly.webview.AppLinks.NoApp

class AppLinksTest {
    @Test
    fun without_the_app_the_sites_own_web_page_comes_first() {
        val url = "intent://r/popular#Intent;scheme=reddit;package=com.reddit.frontpage;" +
            "S.browser_fallback_url=https%3A%2F%2Fwww.reddit.com%2Fr%2Fpopular%3Fa%3D1%2B2;end"
        assertEquals(NoApp.Fallback("https://www.reddit.com/r/popular?a=1+2"), AppLinks.whenNoApp(url))
    }

    @Test
    fun without_a_web_page_the_store_page_of_the_app_opens() {
        val url = "intent://watch?v=x#Intent;scheme=vnd.youtube;package=com.google.android.youtube;end"
        assertEquals(NoApp.Store("com.google.android.youtube"), AppLinks.whenNoApp(url))
    }

    @Test
    fun a_web_page_that_is_not_a_web_address_is_ignored() {
        val url = "intent://x#Intent;scheme=a;package=com.example.app;S.browser_fallback_url=javascript%3Aalert(1);end"
        assertEquals(NoApp.Store("com.example.app"), AppLinks.whenNoApp(url))
    }

    @Test
    fun a_link_naming_no_app_and_no_page_has_nowhere_to_go() {
        assertEquals(NoApp.Nothing, AppLinks.whenNoApp("fb://profile/123"))
        assertEquals(NoApp.Nothing, AppLinks.whenNoApp("intent://x#Intent;scheme=a;end"))
    }

    @Test
    fun links_for_apps_are_told_apart_from_pages_the_browser_shows() {
        listOf("intent://x#Intent;end", "fb://profile/1", "market://details?id=a", "mailto:a@b.c", "tel:123")
            .forEach { assertEquals(it, true, AppLinks.isAppLink(it)) }
        listOf(
            "https://a.com", "HTTP://a.com", "file:///sdcard/a.html", "content://x/y", "about:blank",
            "data:text/html,hi", "javascript:void(0)", "blob:https://a.com/1", "magnet:?xt=urn:btih:a",
            "chrome://version", "not a link",
        ).forEach { assertEquals(it, false, AppLinks.isAppLink(it)) }
    }
}
