/*
 * SPDX-FileCopyrightText: Jelly Holo contributors
 * SPDX-License-Identifier: Apache-2.0
 */

package org.lineageos.jelly.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.io.IOException

class AppUpdateTest {
    private fun release(tag: String, assets: String = APK) = """
        {"tag_name": "$tag", "html_url": "https://github.com/adiirfan/jelly-holo/releases/tag/$tag",
         "body": "## Fixes\r\n\r\n- **Open in app** buttons now open the app.\r\n- Typing fast no longer crashes.",
         "assets": [$assets]}
    """.trimIndent()

    private val asked = mutableListOf<String>()
    private fun answering(json: String): (String) -> ByteArray = { url -> asked += url; json.toByteArray() }

    @Test
    fun a_newer_release_is_offered_with_its_app_file_and_page() {
        val result = AppUpdate.check("1.7", answering(release("v1.8")))
        assertEquals(listOf("https://api.github.com/repos/adiirfan/jelly-holo/releases/latest"), asked)
        val r = (result as AppUpdate.Result.Available).release
        assertEquals("1.8", r.version)
        assertEquals("https://github.com/adiirfan/jelly-holo/releases/download/v1.8/jelly-holo-1.8.apk", r.apkUrl)
        assertEquals("jelly-holo-1.8.apk", r.apkName)
        assertEquals("https://github.com/adiirfan/jelly-holo/releases/tag/v1.8", r.pageUrl)
    }

    @Test
    fun the_same_or_an_older_release_means_up_to_date() {
        assertEquals(AppUpdate.Result.UpToDate("1.7"), AppUpdate.check("1.7", answering(release("v1.7"))))
        assertEquals(AppUpdate.Result.UpToDate("1.7"), AppUpdate.check("1.7", answering(release("v1.6"))))
    }

    @Test
    fun version_numbers_compare_as_numbers_not_letters() {
        assert(AppUpdate.check("1.9", answering(release("v1.10"))) is AppUpdate.Result.Available)
        assertEquals(AppUpdate.Result.UpToDate("1.10"), AppUpdate.check("1.10", answering(release("v1.9"))))
    }

    @Test
    fun a_release_without_an_app_file_still_offers_its_page() {
        val r = (AppUpdate.check("1.7", answering(release("v1.8", assets = ""))) as AppUpdate.Result.Available).release
        assertNull(r.apkUrl)
        assertEquals("https://github.com/adiirfan/jelly-holo/releases/tag/v1.8", r.pageUrl)
    }

    @Test
    fun no_connection_or_a_strange_answer_is_a_failed_check() {
        assertEquals(AppUpdate.Result.Failed, AppUpdate.check("1.7") { throw IOException("offline") })
        assertEquals(AppUpdate.Result.Failed, AppUpdate.check("1.7", answering("<html>rate limited</html>")))
    }

    @Test
    fun release_notes_read_as_plain_text() {
        val r = (AppUpdate.check("1.7", answering(release("v1.8"))) as AppUpdate.Result.Available).release
        assertEquals("Fixes\n\n• Open in app buttons now open the app.\n• Typing fast no longer crashes.", r.notes)
    }

    private companion object {
        const val APK = """{"name": "jelly-holo-1.8.apk",
            "browser_download_url": "https://github.com/adiirfan/jelly-holo/releases/download/v1.8/jelly-holo-1.8.apk"}"""
    }
}
