package com.fujimod.companion

import kotlinx.serialization.json.*
import org.junit.Assert.*
import org.junit.Test

class ContractTest {
    @Test fun sharedReceiverContract() {
        val text = checkNotNull(javaClass.getResource("/receiver.json")).readText()
        val steps = Wire.json.parseToJsonElement(text).jsonArray
        assertTrue(steps.isNotEmpty())
        CompanionCore().use { core ->
            var previous: View? = null
            steps.forEachIndexed { index, step ->
                val fields = step.jsonObject
                val event = fields["tap"]?.jsonArray?.let { tap ->
                    val section = checkNotNull(previous).settings[tap[0].jsonPrimitive.int]
                    val control = section.controls[tap[1].jsonPrimitive.int]
                    assertTrue(control.enabled)
                    Input.Invoke(control.action)
                } ?: Wire.decode<Input>(fields.getValue("input"))
                val (view, effects) = core.dispatch(event)
                val note = "Step $index"
                assertEquals(note, listOf("camera", "photos", "settings", "recipes"), view.destinations.map { it.id })
                assertEquals(note, fields.getValue("effects").jsonArray.map { Wire.decode<Effect>(it) }, effects)
                assertEquals(note, fields.getValue("primary").jsonPrimitive.content, view.primary.action)
                assertEquals(note, fields["enabled"]?.jsonPrimitive?.boolean ?: true, view.primary.enabled)
                assertEquals(note, fields["issue"]?.jsonPrimitive?.content, view.issue)
                fields["tab"]?.let { assertEquals(note, it.jsonPrimitive.content, view.tab) }
                fields["menu"]?.let {
                    val actual = view.settings.map { section -> section.controls.map { it.action } }
                    assertEquals(note, it, Wire.json.encodeToJsonElement(actual))
                }
                fields["receipt"]?.let {
                    assertEquals(note, listOf(it.jsonPrimitive.content), view.receipts?.map { it.item.id })
                }
                previous = view
            }
        }
    }

    @Test fun instancesAreIndependentAndCannotBeReusedAfterClose() {
        val core = CompanionCore()
        core.dispatch(Input.Launch("TEST", hotspot = false, resume = false, camera = "X100T"))
        CompanionCore().use { assertNull(it.dispatch(Input.Refresh).view.camera) }
        core.close()
        core.close()
        assertThrows(IllegalStateException::class.java) { core.dispatch(Input.Refresh) }
    }
}
