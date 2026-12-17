package com.fujimod.companion

import com.fujimod.types.*
import org.junit.Assert.*
import org.junit.Test

class BridgeTest {
    @Test fun applySurvivesCameraSwitch() {
        CompanionCore(studio = true).use { core ->
            assertEquals(Tab.entries, core.view.destinations.map { it.tab })
            assertEquals("Evergreen", core.view.settings.detail?.title)
            val apply = requireNotNull(core.view.apply).event
            val request = core.update(apply).single()
            assertTrue(request.effect is Effect.Write)
            assertFalse(requireNotNull(core.view.apply).enabled)
            assertTrue(core.update(apply).isEmpty())
            core.update(Event.SelectCamera("X100T"))
            core.resolve(request.id, Outcome.CONFIRMED.bincodeSerialize())
            assertNull(core.view.current)
            core.update(Event.SelectCamera("X70"))
            assertEquals("Current on X70", core.view.apply?.title)
        }
    }

    @Test fun unconfirmedWriteNeedsReadback() {
        for (outcome in listOf(Outcome.REJECTED, Outcome.TIMEDOUT, Outcome.DISCONNECTED)) {
            CompanionCore(studio = true).use { core ->
                val request = core.update(requireNotNull(core.view.apply).event).single()
                core.resolve(request.id, outcome.bincodeSerialize())
                assertNotNull(core.view.issue)
                assertNull(core.view.current)
                if (outcome != Outcome.REJECTED) {
                    assertTrue(core.view.needsRefresh)
                    val read = core.update(requireNotNull(core.view.apply).event).single()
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

    @Test fun pairingUsesTheSameRustScopeAndQrValidationAsApple() {
        CompanionCore().use { core ->
            val key = ByteArray(32) { 7 }
            assertEquals("3ae2c4d4f2ae37257f7403c52063c7b7", core.pairingIdentity(key))
            val image = ByteArray(128 * 128)
            fun render(password: String) = core.pairingQr("Test".toByteArray(), password.toByteArray(), key, image)
            assertEquals(-2, render("short"))
            val side = render("12345678")
            assertTrue(side in 1..128)
            assertTrue(image.take(4 * side).all { it.toInt() == -1 })
            assertTrue(image.take(side * side).any { it.toInt() == 0 })
        }
    }

    @Test fun oneWorkerListensForPairedAndStockCameras() {
        CompanionCore().use { core ->
            fun send(input: Connect) = core.update(Event.Connection(input))
            send(Connect.RestoreAddress("192.168.1.4"))
            val grant = send(Connect.Launch(Launch("X70", "paired", true))).single { it.effect is Effect.Authorize }
            val tasks = core.resolve(grant.id, Grant(true).bincodeSerialize())
            val worker = tasks.map { (it.effect as Effect.Device).value }.filterIsInstance<Device.Receive>().single()
            assertTrue(worker.value.paired)
            assertEquals("X70", worker.value.camera)
            assertEquals("192.168.1.4", worker.value.address)
            assertTrue(core.view.connection.paired)
        }
    }

    @Test fun sharedTimelineRequiresMatchingEvidenceAndClearsOnAuthentication() {
        CompanionCore().use { core ->
            fun record(event: String, connection: Long, detail: Long = 0): TimelineScreen {
                val signal = Signal(event, 1000, 1, event, mapOf(
                    "connection" to connection, "detail" to detail, "lastFailure" to 8L))
                core.update(Event.Timeline(TimelineInput.Record(signal)))
                return requireNotNull(core.view.timeline)
            }
            assertNull(record("camera.Report", 1).alert)
            assertNull(record("receiver.ReadOffer", 2, 3).alert)
            record("camera.Report", 3)
            val failed = record("receiver.ReadOffer", 3, 3)
            assertEquals("phoneRejected", failed.alert)
            assertTrue(failed.rows.first().errors)
            assertNull(record("receiver.Authenticated", 4).alert)
        }
    }
}
