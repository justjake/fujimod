package com.fujimod.companion

import com.fujimod.types.*
import org.junit.Assert.*
import org.junit.Test

class BridgeTest {
    @Test fun applySurvivesCameraSwitch() {
        CompanionCore(studio = true).use { core ->
            assertEquals(Tab.entries, core.view.destinations.map { it.tab })
            assertEquals("Evergreen", core.view.settings.detail?.title)
            val apply = Event.Apply(requireNotNull(core.view.apply).target)
            val request = core.update(apply).single()
            assertTrue(request.effect is Effect.Write)
            assertFalse(requireNotNull(core.view.apply).enabled)
            assertTrue(core.update(apply).isEmpty())
            core.update(Event.SelectCamera("X100T"))
            core.resolve(request.id, Outcome.CONFIRMED.bincodeSerialize())
            assertNull(core.view.current)
            core.update(Event.SelectCamera("X70"))
            assertEquals("Unselect", core.view.apply?.title)
        }
    }

    @Test fun unconfirmedWriteNeedsReadback() {
        for (outcome in listOf(Outcome.REJECTED, Outcome.TIMEDOUT, Outcome.DISCONNECTED)) {
            CompanionCore(studio = true).use { core ->
                val request = core.update(Event.Apply(requireNotNull(core.view.apply).target)).single()
                core.resolve(request.id, outcome.bincodeSerialize())
                assertNotNull(core.view.issue)
                assertNull(core.view.current)
                if (outcome != Outcome.REJECTED) {
                    assertTrue(core.view.needsRefresh)
                    val read = core.update(Event.RefreshCamera).single()
                    assertTrue(read.effect is Effect.Read)
                    core.resolve(read.id, Current(1UL).bincodeSerialize())
                    assertEquals(1UL, core.view.current)
                }
                core.update(Event.ResetStudio)
                assertNull(core.view.issue)
                assertNull(core.view.current)
            }
        }
    }

    @Test fun stopBeforeGrant() {
        CompanionCore().use { core ->
            val camera = "X100T 📷"
            core.update(Event.Connection(Connect.Launch(Launch(camera, null, false))))
            assertEquals(camera, core.view.connection.camera)
            val request = core.update(Event.Connection(Connect.Start)).single()
            assertTrue(request.effect is Effect.Authorize)
            core.update(Event.Connection(Connect.Stop))
            assertTrue(core.resolve(request.id, Grant(true).bincodeSerialize()).isEmpty())
            assertEquals("Start Receiving", core.view.connection.primary)
        }
    }
}
