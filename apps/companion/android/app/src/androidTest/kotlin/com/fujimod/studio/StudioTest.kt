package com.fujimod.studio

import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Rule
import org.junit.Test

class StudioTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    private fun tap(text: String) = compose.onNodeWithText(text).performClick()

    private fun awaitText(text: String) {
        compose.waitUntil(5000) {
            compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test fun applySwitchAndRecover() {
        tap("Set as Current")
        awaitText("Current on X70")
        compose.activityRule.scenario.recreate()
        awaitText("Current on X70")
        tap("X70")
        tap("X100T")
        awaitText("Set as Current")
        tap("X100T")
        compose.onAllNodesWithText("X70").onLast().performClick()
        awaitText("Current on X70")
        compose.onNodeWithContentDescription("Design Studio").performClick()
        tap("Timeout")
        tap("Current on X70")
        awaitText("Refresh Camera")
        tap("Refresh Camera")
        awaitText("Current on X70")
    }

    @Test fun transferAndGallery() {
        tap("Camera")
        compose.onNodeWithContentDescription("Pause import").performClick()
        awaitText("Import paused")
        tap("Review")
        tap("DSCF0428")
        tap("Protect")
        compose.onNodeWithContentDescription("4 stars").performClick()
        compose.onNodeWithText("Unprotect").assertIsDisplayed()
        compose.onNodeWithContentDescription("Back").performClick()
        compose.onNodeWithContentDescription("Resume import").performClick()
        compose.waitUntil(12000) {
            compose.onAllNodesWithText("Import Unsaved (5)").fetchSemanticsNodes().isNotEmpty()
        }
        tap("Select")
        tap("DSCF0426")
        tap("Import 1")
        tap("Camera")
        awaitText("Importing photo")
        compose.waitUntil(12000) {
            compose.onAllNodesWithText("1 photo saved").fetchSemanticsNodes().isNotEmpty()
        }
        tap("Review")
        awaitText("Import Unsaved (4)")
        tap("Unsaved")
        tap("Select")
        val trash = compose.onNodeWithContentDescription("Trash")
        trash.assertIsNotEnabled()
        tap("Select All")
        awaitText("Import 4")
        trash.performClick()
        awaitText("Delete 3 sample photos?")
        tap("Cancel")
        trash.performClick()
        tap("Delete")
        awaitText("Import Unsaved (1)")
        compose.onNodeWithText("DSCF0424").assertIsDisplayed()
        compose.onNodeWithText("DSCF0422").assertDoesNotExist()
    }

    @Test fun protectedSettingAndRemix() {
        compose.onNodeWithContentDescription("Back").performClick()
        tap("On Camera")
        compose.onNodeWithText("Evergreen").assertDoesNotExist()
        compose.onNodeWithContentDescription("Back").performClick()
        tap("C1")
        compose.onNodeWithText("Edit").assertDoesNotExist()
        tap("Remix")
        compose.onNodeWithText("Remixed by").assertExists()
        compose.onNodeWithContentDescription("Cancel").performClick()
        compose.onNodeWithContentDescription("Back").performClick()
        tap("C3")
        compose.onNodeWithText("Late Summer").assertIsDisplayed()
        compose.onNodeWithText("Edit").assertIsDisplayed()
        tap("Remix")
        compose.onNodeWithText("Remixed by").assertExists()
        compose.onNodeWithContentDescription("Cancel").performClick()
        compose.onNodeWithText("Late Summer").assertIsDisplayed()
    }
}
