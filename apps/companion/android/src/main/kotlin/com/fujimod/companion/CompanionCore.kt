package com.fujimod.companion

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.*

@Serializable data class Destination(val id: String, val title: String, val heading: String, val icon: String)
@Serializable data class Control(
    val action: String, val title: String, val icon: String, val enabled: Boolean, val checked: Boolean?
)
@Serializable data class Section(val title: String, val value: List<String>?, val controls: List<Control>)
@Serializable data class Capture(
    val filename: String, @SerialName("capture_date") val captureDate: String, val size: Long
)
@Serializable data class Delivery(val id: String, val camera: String, val photo: Capture)
@Serializable data class Receipt(
    val item: Delivery, val saved: Double, val tagged: Boolean, val assetID: String? = null
)
@Serializable data class Recovery(val id: String, val title: String, val message: String, val check: Control?, val retry: Control)
@Serializable data class Pairing(
    val title: String, val code: Boolean, val instruction: String, val name: String,
    val password: String, val submit: Control, val cancel: Control
)
@Serializable data class View(
    val tab: String, val destinations: List<Destination>, val settings: List<Section>,
    val camera: String?, val illustration: String?, val destination: String, val status: String,
    val primary: Control, val primaryRow: Boolean, val alternative: Control?, val geotag: Control,
    val setup: Pairing?, val recovery: List<Recovery>, val issue: String?, val hint: String?,
    val recent: List<String>, val historyVersion: Long, val receipts: List<Receipt>? = null,
    val sources: List<Control>, val source: String, val offer: Control?, val progress: Double?,
)
@Serializable data class Fix(val time: Double, val latitude: Double, val longitude: Double, val accuracy: Double)
@Serializable data class GalleryAction(val action: String, val enabled: Boolean? = null, val handle: Long? = null)

@Serializable sealed interface Input {
    @Serializable @SerialName("launch") data class Launch(
        val name: String, val hotspot: Boolean, val resume: Boolean, val suspends: Boolean = false,
        val profile: String? = null, val camera: String? = null
    ) : Input
    @Serializable @SerialName("refresh") data object Refresh : Input
    @Serializable @SerialName("navigate") data class Navigate(val tab: String) : Input
    @Serializable @SerialName("invoke") data class Invoke(
        val action: String, val id: String? = null, val handle: Long? = null
    ) : Input
    @Serializable @SerialName("permission") data class Permission(val run: Long, val granted: Boolean) : Input
    @Serializable @SerialName("ended") data class Ended(val run: Long) : Input
    @Serializable @SerialName("failure") data class Failure(val message: String) : Input
    @Serializable @SerialName("history") data class History(val items: List<Receipt>) : Input
    @Serializable @SerialName("locationPermission") data class LocationPermission(val granted: Boolean) : Input
    @Serializable @SerialName("location") data class Location(val fix: Fix) : Input
    @Serializable @SerialName("locationError") data class LocationError(val message: String) : Input
    @Serializable @SerialName("transferExpired") data class TransferExpired(val request: Long) : Input
    @Serializable @SerialName("pairingResult") data class PairingResult(
        val request: Long, val status: Int, val profile: String? = null
    ) : Input
}

@Serializable sealed interface Effect {
    @Serializable @SerialName("loadHistory") data class LoadHistory(val retry: String?) : Effect
    @Serializable @SerialName("authorizePhotos") data class AuthorizePhotos(val run: Long) : Effect
    @Serializable @SerialName("receive") data class Receive(val run: Long, val camera: String?, val live: Boolean) : Effect
    @Serializable @SerialName("preferences") data class Preferences(val camera: String?, val resume: Boolean) : Effect
    @Serializable @SerialName("stop") data object Stop : Effect
    @Serializable @SerialName("authorizeLocation") data object AuthorizeLocation : Effect
    @Serializable @SerialName("track") data class Track(val enabled: Boolean) : Effect
    @Serializable @SerialName("matched") data class Matched(val fix: Fix?) : Effect
    @Serializable @SerialName("beginTransfer") data class BeginTransfer(val request: Long) : Effect
    @Serializable @SerialName("endTransfer") data class EndTransfer(val request: Long) : Effect
    @Serializable @SerialName("authorizeRead") data class AuthorizeRead(val request: Long) : Effect
    @Serializable @SerialName("fetch") data class Fetch(val request: Long, val id: String) : Effect
    @Serializable @SerialName("cancelFetch") data object CancelFetch : Effect
    @Serializable @SerialName("setLocation") data class SetLocation(
        val request: Long, val id: String, val point: List<Double>?
    ) : Effect
    @Serializable @SerialName("gallery") data class Gallery(val input: GalleryAction) : Effect
    @Serializable @SerialName("loadRecipes") data object LoadRecipes : Effect
    @Serializable @SerialName("saveRecipes") data class SaveRecipes(val request: Long, val content: String) : Effect
    @Serializable @SerialName("renderCode") data class RenderCode(val request: Long) : Effect
    @Serializable @SerialName("clearCode") data object ClearCode : Effect
    @Serializable @SerialName("savePairing") data class SavePairing(val request: Long) : Effect
    @Serializable @SerialName("forgetPairing") data class ForgetPairing(val request: Long) : Effect
    @Serializable @SerialName("openUrl") data class OpenUrl(val url: String) : Effect
}

data class Frame(val view: View, val effects: List<Effect>)

// Serde and Swift encode an enum as {"case":{...}}. Kotlin uses an internal tag.
// Only the outer envelope changes. Control IDs pass through verbatim.
internal object Wire {
    val json = Json { ignoreUnknownKeys = true }
    inline fun <reified T> decode(value: JsonElement): T {
        val (tag, fields) = value.jsonObject.entries.single()
        return json.decodeFromJsonElement(JsonObject(fields.jsonObject + ("type" to JsonPrimitive(tag))))
    }
    fun encode(event: Input): ByteArray {
        val fields = json.encodeToJsonElement<Input>(event).jsonObject
        val tag = fields.getValue("type").jsonPrimitive.content
        return JsonObject(mapOf(tag to JsonObject(fields - "type"))).toString().encodeToByteArray()
    }
}

/** Own one per app. Dispatch effects once, then retain just the view for rendering. */
class CompanionCore : AutoCloseable {
    companion object {
        init { System.loadLibrary("fujimod_companion") }
    }

    private external fun createNative(): Long
    private external fun dropNative(handle: Long)
    private external fun dispatchNative(handle: Long, event: ByteArray, revision: Long): ByteArray

    private var handle = createNative()
    private var previous: View? = null

    @Synchronized fun dispatch(event: Input): Frame {
        check(handle != 0L) { "Closed companion core" }
        val bytes = dispatchNative(handle, Wire.encode(event), previous?.historyVersion ?: -1L)
        val frame = Wire.json.parseToJsonElement(bytes.decodeToString()).jsonObject
        val incoming = Wire.json.decodeFromJsonElement<View>(frame.getValue("view"))
        val view = if (incoming.receipts == null) incoming.copy(receipts = previous?.receipts) else incoming
        val effects = frame.getValue("effects").jsonArray.map { Wire.decode<Effect>(it) }
        previous = view
        return Frame(view, effects)
    }

    @Synchronized override fun close() {
        if (handle != 0L) {
            dropNative(handle)
            handle = 0
            previous = null
        }
    }
}
