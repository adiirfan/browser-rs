/*
 * SPDX-FileCopyrightText: Jelly Holo contributors
 * SPDX-License-Identifier: Apache-2.0
 */

package org.lineageos.jelly.update

import org.json.JSONObject
import org.lineageos.jelly.ytdlp.isNewer

/**
 * Asks GitHub for Jelly Holo's latest release. Only ever run when the user taps
 * "Check for updates": the browser never checks on its own.
 */
object AppUpdate {
    const val LATEST = "https://api.github.com/repos/adiirfan/browser-rs/releases/latest"

    data class Release(
        val version: String,
        val notes: String,
        val pageUrl: String,
        val apkUrl: String?,
        val apkName: String?,
    )

    sealed interface Result {
        data class UpToDate(val version: String) : Result
        data class Available(val release: Release) : Result
        data object Failed : Result
    }

    fun check(current: String, fetch: (String) -> ByteArray): Result = try {
        val release = parse(fetch(LATEST).decodeToString())
        if (isNewer(release.version, current)) Result.Available(release) else Result.UpToDate(current)
    } catch (e: Exception) {
        Result.Failed
    }

    private fun parse(json: String): Release {
        val o = JSONObject(json)
        val apk = o.optJSONArray("assets")?.let { assets ->
            (0 until assets.length()).map { assets.getJSONObject(it) }
                .firstOrNull { it.optString("name").endsWith(".apk", ignoreCase = true) }
        }
        return Release(
            version = o.getString("tag_name").removePrefix("v"),
            notes = plain(o.optString("body")),
            pageUrl = o.getString("html_url"),
            apkUrl = apk?.optString("browser_download_url")?.takeIf { it.startsWith("https://") },
            apkName = apk?.optString("name"),
        )
    }

    /** Release notes as written on GitHub, without the marks for headings, bold and lists. */
    private fun plain(markdown: String): String = markdown.replace("\r\n", "\n").lines().joinToString("\n") {
        it.replace("**", "")
            .replace(Regex("^#+\\s*"), "")
            .replace(Regex("^\\s*[-*]\\s+"), "• ")
    }.trim()
}
