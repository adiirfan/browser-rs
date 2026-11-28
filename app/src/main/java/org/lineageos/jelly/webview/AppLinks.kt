/*
 * SPDX-FileCopyrightText: Jelly Holo contributors
 * SPDX-License-Identifier: Apache-2.0
 */

package org.lineageos.jelly.webview

import java.net.URLDecoder

/**
 * Links meant for an app ("Open in app" buttons use intent:// links, some use the app's
 * own scheme). The browser can't ask Android which apps are installed, so it just tries
 * to open the app, and only when that fails decides where to go instead.
 */
object AppLinks {
    sealed interface NoApp {
        /** The site's own web page for this link. */
        data class Fallback(val url: String) : NoApp

        /** The app's page in the store. */
        data class Store(val pkg: String) : NoApp

        data object Nothing : NoApp
    }

    /** Kinds of address the browser shows (or handles) itself; any other is for an app. */
    private val OWN_SCHEMES = setOf(
        "http", "https", "file", "content", "chrome", "about", "data", "javascript", "blob", "inline", "magnet",
    )

    fun isAppLink(url: String): Boolean {
        val scheme = Regex("^([a-zA-Z][a-zA-Z0-9+.-]*):").find(url)?.groupValues?.get(1) ?: return false
        return scheme.lowercase() !in OWN_SCHEMES
    }

    /** Where to go when the app this link is for isn't installed. */
    fun whenNoApp(url: String): NoApp {
        val fields = url.substringAfter("#Intent;", "").substringBefore(";end").split(';')
        fun field(name: String) = fields.firstOrNull { it.startsWith("$name=") }?.substringAfter('=')

        val fallback = field("S.browser_fallback_url")?.let(::decode)
        if (fallback != null && (fallback.startsWith("https://") || fallback.startsWith("http://"))) {
            return NoApp.Fallback(fallback)
        }
        val pkg = field("package")?.takeIf { it.isNotBlank() }
        return if (pkg != null) NoApp.Store(pkg) else NoApp.Nothing
    }

    /** Like Android reads these links: %xx is decoded, a "+" stays a "+". */
    private fun decode(s: String): String? =
        runCatching { URLDecoder.decode(s.replace("+", "%2B"), "UTF-8") }.getOrNull()
}
