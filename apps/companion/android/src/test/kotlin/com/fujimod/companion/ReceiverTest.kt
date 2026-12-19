package com.fujimod.companion

import com.fujimod.types.*
import java.io.DataInputStream
import java.net.ServerSocket
import java.net.Socket
import java.nio.ByteBuffer
import java.security.SecureRandom
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit.SECONDS
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ReceiverTest {
    @get:Rule val temporary = TemporaryFolder()
    private val folder get() = temporary.root.absolutePath
    private val guid = ByteArray(16) { it.toByte() }
    private val key = ByteArray(32).also(SecureRandom()::nextBytes)
    private val port by lazy { ServerSocket(0).use { it.localPort } }
    private val stock = Receive(address = "invalid", camera = "X70", paired = false)
    private val noPhoto: (CaptureFile, PhotoPublication) -> Boolean = { _, _ -> error("Unexpected photo") }

    private fun CompanionCore.start(paired: Boolean): Receive {
        val launch = if (paired) Launch(null, pairingIdentity(key), false) else Launch("X70", null, false)
        update(Event.Connection(Connect.Launch(launch)))
        if (!paired) update(Event.Connection(Connect.EditAddress("invalid")))
        val permission = update(Event.Connection(Connect.Start)).single()
        val effects = resolve(permission.id, Grant(true).bincodeSerialize())
        return effects.mapNotNull { (it.effect as? Effect.Device)?.value }
            .filterIsInstance<Device.Receive>().single().value
    }

    @Test fun refreshAndEndUseTheSameCruxApp() {
        CompanionCore().use { core ->
            val request = core.start(false)
            val states = mutableListOf<String>()
            val worker = core.receiver()
            worker.receive(request, folder, "FUJI-TEST", guid, onRequests = {
                assertFalse(Thread.holdsLock(core))
                states.add(core.view.connection.status)
            }, publish = noPhoto)
            assertEquals(listOf("Transfer failed", "Idle"), states)
            assertEquals("Check the camera IPv4 address.", core.view.connection.issue)
            assertEquals("Resume", core.view.connection.primary)
            assertThrows(IllegalStateException::class.java) {
                worker.receive(request, folder, "FUJI-TEST", guid, onRequests = {}, publish = noPhoto)
            }
            assertFalse(worker.gallery(GalleryAction.Done))
            worker.stop()
            worker.close()
        }
    }

    @Test fun stopBeforeRunAndInvalidInputsReleaseTheWorker() {
        CompanionCore().use { core ->
            val worker = core.receiver()
            assertTrue(worker.gallery(GalleryAction.Done))
            worker.stop()
            worker.receive(stock, folder, "FUJI-TEST", guid, onRequests = {}, publish = noPhoto)
            assertNull(core.view.connection.issue)
            fun reject(request: Receive, id: ByteArray, secret: ByteArray? = null) {
                assertThrows(IllegalArgumentException::class.java) {
                    core.receiver().receive(request, folder, "FUJI-TEST", id, secret, onRequests = {}, publish = noPhoto)
                }
            }
            reject(stock, ByteArray(15))
            reject(stock.copy(paired = true), guid, ByteArray(31))
            reject(stock.copy(paired = true), guid)
            reject(stock.copy(camera = "X\u000070"), guid)
            core.receiver().close()
        }
    }

    @Test fun callbackExceptionPropagatesAndReleasesBothBorrows() {
        CompanionCore().use { core ->
            val failure = IllegalStateException("Refresh failed")
            val request = core.start(false)
            var calls = 0
            val thrown = assertThrows(IllegalStateException::class.java) {
                core.receiver().receive(request, folder, "FUJI-TEST", guid, onRequests = {
                    calls++
                    throw failure
                }, publish = noPhoto)
            }
            assertSame(failure, thrown)
            assertEquals(1, calls)
            assertEquals("Idle", core.view.connection.status)
            core.receiver().close()
        }
    }

    @Test(timeout = 10000) fun closeWhileNativeCallbackIsOnTheStack() {
        val core = CompanionCore()
        val worker = core.receiver()
        val entered = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val executor = Executors.newSingleThreadExecutor()
        try {
            val task = executor.submit {
                worker.receive(stock, folder, "FUJI-TEST", guid, onRequests = {
                    entered.countDown()
                    assertTrue(resume.await(5, SECONDS))
                }, publish = noPhoto)
            }
            assertTrue(entered.await(3, SECONDS))
            assertThrows(IllegalStateException::class.java) { core.receiver() }
            core.update(Event.Pulse)
            worker.close()
            core.close()
            core.close()
            assertThrows(IllegalStateException::class.java) { core.update(Event.Pulse) }
            resume.countDown()
            task.get(3, SECONDS)
            worker.stop()
        } finally {
            resume.countDown()
            core.close()
            executor.shutdownNow()
        }
    }

    @Test fun locationUsesTheSharedTrack() {
        CompanionCore().use { core ->
            val fix = Fix(1000.0, 42.0, -73.0, 10.0)
            core.update(Event.Connection(Connect.Geotag(GeoMode.RECORD)))
            core.update(Event.Connection(Connect.LocationPermission(true)))
            core.update(Event.Connection(Connect.Sample(fix)))
            assertEquals(fix, core.closest(1001.0))
            assertNull(core.closest(1301.0))
        }
    }

    @Test(timeout = 20000) fun liveTransferPublishesOnceAndStopWakesListener() {
        val executor = Executors.newSingleThreadExecutor()
        val listening = CountDownLatch(1)
        val asset = "content://photos/📷"
        val path = temporary.newFolder("camera 📷")
        val core = CompanionCore()
        val worker = core.Receiver(port)
        val request = core.start(true)
        val progress = mutableListOf<PhotoTransfer>()
        var published = 0
        lateinit var reservation: PhotoPublication
        try {
            val task = executor.submit {
                val thread = Thread.currentThread()
                worker.receive(request, path.path, "FUJI-TEST", guid, key, onRequests = {
                    assertSame(thread, Thread.currentThread())
                    val connection = core.view.connection
                    connection.delivery.current?.let(progress::add)
                    if (connection.status == "Listening") listening.countDown()
                }) { file, publication ->
                    assertSame(thread, Thread.currentThread())
                    assertFalse(Thread.holdsLock(core))
                    assertEquals("DSCF0001.JPG", file.filename)
                    assertEquals("20261212T090000", file.captureDate)
                    assertArrayEquals(jpeg, path.resolve("incoming.part").readBytes())
                    reservation = publication
                    assertTrue(publication.prepare(asset, tagged = true))
                    assertTrue(path.resolve("${file.id}.publishing").exists())
                    assertThrows(IllegalStateException::class.java) { publication.prepare(asset) }
                    published++
                    true
                }
            }
            assertTrue("Could not start REC listener", listening.await(5, SECONDS))
            try {
                offer(duplicate = false)
                offer(duplicate = true)
                core.update(Event.Connection(Connect.Stop))
            } finally {
                worker.stop()
                task.get(5, SECONDS)
            }
            val delivery = core.view.connection.delivery
            assertEquals("127.0.0.1", delivery.peer)
            assertNotNull(delivery.lastContactMs)
            assertNull(delivery.current)
            assertNull(delivery.issue)
            val halfway = progress.first { it.received == 2u }
            assertEquals(2u, halfway.depth)
            assertEquals(2u, halfway.total)
            assertEquals(4u, halfway.size)
            assertEquals(0.5, halfway.photoProgress, 0.0)
            assertEquals(0.25, halfway.queueProgress, 0.0)
            val saving = progress.first { it.status == "Saving" }
            assertEquals(1.0, saving.photoProgress, 0.0)
            assertEquals(0.5, saving.queueProgress, 0.0)
            assertTrue(progress.any { it.completed == 1u && it.depth == 1u && it.total == 2u })
            assertTrue(delivery.history.any { it.title == "Camera authenticated" && it.detail == delivery.peer })
            assertTrue(delivery.history.any { it.title == "Photo saved" && it.detail == "1 left" })
            assertTrue(delivery.history.any { it.title == "Already saved" && it.detail == "0 left" })
            assertEquals(1, published)
            assertEquals("Idle", core.view.connection.status)
            assertThrows(IllegalStateException::class.java) { reservation.prepare(asset) }
            core.update(Event.Navigate(Tab.REVIEW))
            core.update(Event.History)
            val row = core.view.connection.history.single().rows.single()
            assertTrue(row.tagged)
            assertEquals(asset, row.asset)

            // Recreate the state after the library commits but before receipt promotion.
            val saved = path.resolve("${row.key}.saved")
            assertTrue(saved.renameTo(path.resolve("${row.key}.publishing")))
            core.restoreHistory(path.path) { false }
            val retry = core.view.connection.recovery.single().token
            assertThrows(IllegalStateException::class.java) {
                core.restoreHistory(path.path, retry) { error("Lookup failed") }
            }
            core.restoreHistory(path.path) {
                assertFalse(Thread.holdsLock(core))
                assertEquals(asset, it)
                true
            }
            assertTrue(saved.exists())
            assertTrue(core.view.connection.recovery.isEmpty())
        } finally {
            core.close()
            executor.shutdownNow()
        }
    }

    @Test fun reservationIsThreadBoundAndExpiresWithoutPreparation() {
        val publication = PhotoPublication { _, _ -> error("Expired publication") }
        val executor = Executors.newSingleThreadExecutor()
        try {
            executor.submit {
                assertThrows(IllegalStateException::class.java) { publication.prepare("wrong thread") }
            }.get(3, SECONDS)
            publication.invalidate()
            assertThrows(IllegalStateException::class.java) { publication.prepare("expired") }
        } finally {
            executor.shutdownNow()
        }
    }

    private val jpeg = byteArrayOf(-1, -40, -1, -39)

    // One small, single-byte-length protobuf offer from core/companion.proto.
    private fun offer(duplicate: Boolean) = Socket("127.0.0.1", port).use { socket ->
        socket.soTimeout = 3000
        val input = DataInputStream(socket.getInputStream())
        val output = socket.getOutputStream()
        val nonce = ByteArray(32) { (it + 32).toByte() }
        output.write(nonce + byteArrayOf(2, 18, 0))
        val peer = ByteArray(32).also(input::readFully)
        fun tag(record: Int, payload: ByteArray): ByteArray {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(key, "HmacSHA256"))
            mac.update("Fujimod REC".toByteArray() + nonce + peer)
            mac.update(ByteBuffer.allocate(4).putInt(record).array())
            return mac.doFinal(payload).copyOf(16)
        }
        fun expect(record: Int, vararg payload: Byte) {
            assertEquals(payload.size, input.readUnsignedByte())
            assertArrayEquals(payload + tag(record, payload), ByteArray(payload.size + 16).also(input::readFully))
        }
        expect(0)
        val metadata = byteArrayOf(10, 12) + "DSCF0001.JPG".toByteArray() +
            byteArrayOf(18, 15) + "20261212T090000".toByteArray() + byteArrayOf(24, 4, 32, if (duplicate) 1 else 2)
        val frame = byteArrayOf(26, metadata.size.toByte()) + metadata
        output.write(byteArrayOf(frame.size.toByte()) + frame + tag(1, frame))
        if (duplicate) {
            expect(2, 32, 2)
        } else {
            expect(2, 32, 1)
            output.write(byteArrayOf(4, 10, 2, jpeg[0], jpeg[1], 4, 10, 2, jpeg[2], jpeg[3]))
            expect(-1, 32, 2)
        }
    }
}
