package com.fujimod.companion

import com.fujimod.types.*

/** The shell owns one bridge. Finish reading its view before handing requests to adapters. */
class CompanionCore(studio: Boolean = false) : AutoCloseable {
    companion object { init { System.loadLibrary("fujimod_companion") } }

    private external fun createNative(studio: Boolean): Long
    private external fun dropNative(handle: Long)
    private external fun updateNative(handle: Long, event: ByteArray): ByteArray
    private external fun resolveNative(handle: Long, id: Int, response: ByteArray): ByteArray
    private external fun viewNative(handle: Long): ByteArray

    private var handle = createNative(studio)
    @Volatile var view: Screen = Screen.bincodeDeserialize(viewNative(handle))
        private set

    @Synchronized fun update(event: Event): List<Request> {
        check(handle != 0L)
        return consume(updateNative(handle, event.bincodeSerialize()))
    }

    @Synchronized fun resolve(id: UInt, response: ByteArray): List<Request> {
        check(handle != 0L)
        return consume(resolveNative(handle, id.toInt(), response))
    }

    private fun consume(bytes: ByteArray): List<Request> {
        val requests = Requests.bincodeDeserialize(bytes)
        if (requests.any { it.effect is Effect.Render }) {
            view = Screen.bincodeDeserialize(viewNative(handle))
        }
        return requests.filterNot { it.effect is Effect.Render }
    }

    @Synchronized override fun close() {
        if (handle != 0L) dropNative(handle)
        handle = 0L
    }
}
