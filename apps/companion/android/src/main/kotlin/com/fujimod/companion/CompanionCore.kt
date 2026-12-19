package com.fujimod.companion

import com.fujimod.types.*
import java.util.function.BiPredicate
import java.util.function.Predicate

/** The shell owns one bridge. Finish reading its view before handing requests to adapters. */
class CompanionCore(studio: Boolean = false) : AutoCloseable {
    companion object { init { System.loadLibrary("fujimod_companion") } }

    /** Stable receipt scope for Launch.paired. Keep the key in platform storage. */
    external fun pairingIdentity(key: ByteArray): String
    /** Returns the square grayscale image width, or the error code for Connect.Code. */
    external fun pairingQr(ssid: ByteArray, password: ByteArray, key: ByteArray, output: ByteArray): Int

    private external fun createNative(studio: Boolean): Long
    private external fun dropNative(handle: Long)
    private external fun updateNative(handle: Long, event: ByteArray): ByteArray
    private external fun resolveNative(handle: Long, id: Int, response: ByteArray): ByteArray
    private external fun viewNative(handle: Long): ByteArray
    private external fun receiverNative(loopbackPort: Int): Long
    private external fun stopNative(token: Long)
    private external fun freeReceiverNative(token: Long)
    private external fun galleryNative(token: Long, action: ByteArray): Boolean
    private external fun receiveNative(
        handle: Long, token: Long, folder: String, name: String, camera: String?,
        guid: ByteArray, key: ByteArray?, address: String?, trace: Boolean,
        callback: BiPredicate<ByteArray?, Long?>,
    )
    private external fun preparePhotoNative(publication: Long, asset: String, tagged: Boolean): Boolean
    private external fun closestNative(handle: Long, time: Double): ByteArray?
    private external fun restoreNative(
        handle: Long, folder: String, retry: String?, exists: Predicate<String>,
    )

    private var handle = createNative(studio)
    private var closed = false
    private var worker: Receiver? = null
    private var receiving: Thread? = null
    private var restoring = false

    @Volatile var view: Screen = Screen.bincodeDeserialize(viewNative(handle))
        private set

    @Synchronized fun update(event: Event): List<Request> {
        check(!closed)
        return consume(updateNative(handle, event.bincodeSerialize()))
    }

    @Synchronized fun resolve(id: UInt, response: ByteArray): List<Request> {
        check(!closed)
        return consume(resolveNative(handle, id.toInt(), response))
    }

    private fun consume(bytes: ByteArray): List<Request> {
        val requests = Requests.bincodeDeserialize(bytes)
        if (requests.any { it.effect is Effect.Render }) {
            view = Screen.bincodeDeserialize(viewNative(handle))
        }
        return requests.filterNot { it.effect is Effect.Render }
    }

    /** Time uses the same epoch as Fix.time, seconds since 2001-01-01 UTC. */
    @Synchronized fun closest(time: Double): Fix? {
        check(!closed)
        return closestNative(handle, time)?.let { Fix.bincodeDeserialize(it) }
    }

    /** Blocking Device.Restore adapter. The asset lookup runs under the Rust journal lock. */
    fun restoreHistory(folder: String, retry: String? = null, exists: (String) -> Boolean): List<Request> {
        val app = synchronized(this) {
            check(!closed && !restoring && receiving !== Thread.currentThread())
            restoring = true
            handle
        }
        try {
            restoreNative(app, folder, retry, Predicate(exists))
        } finally {
            synchronized(this) {
                restoring = false
                releaseIfClosed()
            }
        }
        return synchronized(this) {
            if (closed) emptyList() else update(Event.Connection(Connect.Refresh))
        }
    }

    /** Create one single-use worker per Device.Receive, before scheduling its blocking call. */
    fun receiver() = Receiver(0)

    inner class Receiver internal constructor(loopbackPort: Int) : AutoCloseable {
        private val token: Long
        private var stopped = false

        init {
            synchronized(this@CompanionCore) {
                check(!closed && worker == null)
                require(loopbackPort in 0..65535)
                token = receiverNative(loopbackPort)
                worker = this
            }
        }

        /** Safe during receive, including from another thread or a publication callback. */
        fun stop() = synchronized(this@CompanionCore) {
            if (worker === this && !stopped) {
                stopped = true
                stopNative(token)
            }
        }

        fun gallery(action: GalleryAction): Boolean = synchronized(this@CompanionCore) {
            worker === this && !stopped && galleryNative(token, action.bincodeSerialize())
        }

        /**
         * Run on a worker thread. Both callbacks are synchronous on that thread.
         * onRequests sees the effects after each Crux refresh and after Ended, even
         * for a render alone. Dispatch UI work to the UI thread there.
         *
         * Publish from folder/incoming.part. Reserve the asset with prepare before
         * committing it, and return true only once the system library has saved it.
         */
        fun receive(
            request: Receive, folder: String, name: String, guid: ByteArray,
            key: ByteArray? = null, trace: Boolean = false,
            onRequests: (List<Request>) -> Unit,
            publish: (CaptureFile, PhotoPublication) -> Boolean,
        ) {
            val core = this@CompanionCore
            val app = synchronized(core) {
                check(worker === this && receiving == null)
                receiving = Thread.currentThread()
                handle
            }
            val ended: List<Request>?
            try {
                require(request.paired == (key != null)) { "Pairing key must match the receive request" }
                if (!synchronized(core) { stopped }) {
                    receiveNative(
                        app, token, folder, name, request.camera, guid, key, request.address, trace,
                    ) { data, ptr ->
                        if (data == null) {
                            val requests = synchronized(core) {
                                if (closed) null else update(Event.Connection(Connect.Refresh))
                            }
                            requests?.let(onRequests)
                            true
                        } else {
                            val file = CaptureFile.bincodeDeserialize(data)
                            val publication = PhotoPublication { asset, tagged ->
                                preparePhotoNative(checkNotNull(ptr), asset, tagged)
                            }
                            try {
                                publish(file, publication)
                            } finally {
                                publication.invalidate()
                            }
                        }
                    }
                }
            } finally {
                ended = synchronized(core) {
                    receiving = null
                    release()
                    if (closed) null else update(Event.Connection(Connect.Ended))
                }
            }
            ended?.let(onRequests)
        }

        private fun release() {
            worker = null
            freeReceiverNative(token)
            releaseIfClosed()
        }

        override fun close() = synchronized(this@CompanionCore) {
            if (worker === this) {
                if (receiving == null) release() else stop()
            }
        }
    }

    // The blocking calls borrow the runtime outside this monitor. The last return
    // consumes the runtime if close raced either call. No joins on the UI thread.
    private fun releaseIfClosed() {
        if (closed && worker == null && !restoring && handle != 0L) {
            dropNative(handle)
            handle = 0L
        }
    }

    @Synchronized override fun close() {
        closed = true
        worker?.close()
        releaseIfClosed()
    }
}

/** One reservation, valid only inside the synchronous publish callback. */
class PhotoPublication internal constructor(private var reserve: ((String, Boolean) -> Boolean)?) {
    private val owner = Thread.currentThread()

    fun prepare(asset: String, tagged: Boolean = false): Boolean {
        check(Thread.currentThread() === owner)
        val prepare = checkNotNull(reserve)
        reserve = null
        return prepare(asset, tagged)
    }

    internal fun invalidate() { reserve = null }
}
