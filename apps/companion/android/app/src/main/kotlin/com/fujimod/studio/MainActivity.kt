package com.fujimod.studio

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.fujimod.companion.CompanionCore
import com.fujimod.types.*
import com.fujimod.types.Tab
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal val currentSettingColor = Color(0xffffd547)

class MainActivity : ComponentActivity() {
    private val session by viewModels<Studio>()
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.BLACK)
        )
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(
                background = Color.Black, surface = Color(0xff18181a)
            )) { Companion(session) }
        }
    }
}

// The simulated device, like the native bridge, survives configuration changes.
internal class Studio : ViewModel() {
    private val core = CompanionCore(studio = true)
    var screen by mutableStateOf(core.view)
        private set
    var reply by mutableStateOf(Outcome.CONFIRMED)
    private var clock: Job? = null
    private val applied = mutableMapOf<String, ULong?>()

    fun send(event: Event) {
        if (event == Event.ResetStudio && screen.canReset) applied.clear()
        consume(core.update(event))
    }

    private fun consume(requests: List<Request>) {
        screen = core.view
        if (!screen.ticking) {
            clock?.cancel()
            clock = null
        } else if (clock == null) {
            clock = viewModelScope.launch {
                while (screen.ticking) {
                    delay(500)
                    send(Event.Pulse)
                }
            }
        }
        for (request in requests) {
            when (val operation = request.effect) {
                is Effect.Write -> {
                    val response = reply
                    val target = operation.value
                    viewModelScope.launch {
                        delay(650)
                        if (response == Outcome.CONFIRMED) applied[target.camera] = target.setting
                        consume(core.resolve(request.id, response.bincodeSerialize()))
                    }
                }
                is Effect.Read -> {
                    val current = Current(applied[operation.value.camera])
                    consume(core.resolve(request.id, current.bincodeSerialize()))
                }
                else -> error("Unexpected Studio request: ${operation.javaClass.simpleName}")
            }
        }
    }

    override fun onCleared() = core.close()
}

@Composable
private fun Companion(studio: Studio) {
    val screen = studio.screen
    val camera = requireNotNull(screen.preview)
    val photo = { input: PhotoInput -> studio.send(Event.Photo(camera.name, input)) }
    val reviewing = screen.tab == Tab.REVIEW
    val shot = camera.detail.takeIf { reviewing }
    val settings = screen.tab == Tab.SETTINGS
    val path = screen.settingsPath
    val back = settings && path.isNotEmpty()
    val detail = screen.settings.detail.takeIf { settings }
    val editing = detail?.editing == true
    val send = studio::send
    val library = { event: LibraryEvent -> send(Event.Library(event)) }
    val goBack = { if (shot != null) photo(PhotoInput.Close) else send(Event.Back) }
    BackHandler(enabled = back || shot != null, onBack = goBack)

    Scaffold(
        topBar = {
            Row(Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically) {
                if (back || shot != null) IconButton(goBack) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, if (editing) "Cancel" else "Back")
                }
                if (shot == null) CameraMenu(screen, send)
                Spacer(Modifier.weight(1f))
                if (screen.tab == Tab.CAMERA) {
                    camera.battery?.let { Text("Battery $it%", style = MaterialTheme.typography.bodyMedium) }
                }
                if (reviewing && shot == null) {
                    TextButton({ photo(PhotoInput.Select) }) { Text(camera.selectionTitle) }
                } else if (!editing && shot == null) ReplyMenu(studio)
                when {
                    editing -> TextButton({ library(LibraryEvent.Save) }, enabled = detail.canSave) { Text("Done") }
                    detail != null -> {
                        detail.remix?.let { action ->
                            TextButton({ library(LibraryEvent.Remix) }) { Text(action) }
                        }
                        detail.edit?.let { action ->
                            TextButton({ library(LibraryEvent.Edit) }) { Text(action) }
                        }
                    }
                    back -> IconButton({ library(LibraryEvent.New) }) {
                        Icon(Icons.Default.Add, "New custom setting")
                    }
                }
            }
        },
        bottomBar = {
            NavigationBar {
                for (destination in screen.destinations) {
                    val tab = destination.tab
                    NavigationBarItem(selected = tab == screen.tab,
                        onClick = { send(Event.Navigate(tab)) },
                        icon = { Icon(painterResource(when (tab) {
                            Tab.CAMERA -> R.drawable.camera
                            Tab.RECORD -> R.drawable.record
                            Tab.REVIEW -> R.drawable.review
                            Tab.SETTINGS -> R.drawable.settings
                        }), null) }, label = { Text(destination.title) })
                }
            }
        }
    ) { padding ->
        Box(Modifier.padding(padding).fillMaxSize().imePadding(), contentAlignment = Alignment.TopCenter) {
            if (reviewing) {
                if (shot == null) Gallery(camera, photo)
                else InspectShot(shot, photo)
            } else Column(Modifier.widthIn(max = 640.dp).fillMaxWidth().padding(horizontal = 20.dp)) {
                val destination = screen.destinations.first { it.tab == screen.tab }
                val title = detail?.title ?: if (back) "Library" else destination.title
                key(screen.tab, path, detail?.title) {
                    when {
                        detail != null -> Column(Modifier.verticalScroll(rememberScrollState())) {
                            if (screen.tab != Tab.CAMERA) Heading(title)
                            Setting(screen, detail, send, library)
                        }
                        back -> Collection(screen.settings, library)
                        else -> {
                            if (screen.tab != Tab.CAMERA) Heading(title)
                            when (screen.tab) {
                                Tab.SETTINGS -> Favorites(screen, send, library)
                                Tab.CAMERA -> Dashboard(camera, photo)
                                Tab.REVIEW -> Unit
                                Tab.RECORD -> Text("Live view unavailable", color = Color.LightGray)
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun Heading(title: String) {
    Text(title, Modifier.padding(top = 8.dp, bottom = 18.dp), style = MaterialTheme.typography.headlineLarge,
        fontWeight = FontWeight.Bold)
}

@Composable
private fun CameraMenu(screen: Screen, send: (Event) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton({ open = true }) {
            Text(screen.selected.orEmpty(), color = Color.White)
            Icon(Icons.Default.ArrowDropDown, "Select camera", tint = Color.White)
        }
        DropdownMenu(open, { open = false }) {
            for (camera in screen.cameras) DropdownMenuItem(
                text = { Text(camera) },
                trailingIcon = { if (camera == screen.selected) Icon(Icons.Default.Check, "Selected") },
                onClick = { open = false; send(Event.SelectCamera(camera)) }
            )
        }
    }
}

@Composable
private fun ReplyMenu(studio: Studio) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton({ open = true }) { Icon(Icons.Default.Build, "Design Studio") }
        DropdownMenu(open, { open = false }) {
            for ((outcome, label) in listOf(
                Outcome.CONFIRMED to "Success", Outcome.REJECTED to "Reject",
                Outcome.TIMEDOUT to "Timeout", Outcome.DISCONNECTED to "Disconnect"
            )) DropdownMenuItem(text = { Text(label) },
                trailingIcon = { if (studio.reply == outcome) Icon(Icons.Default.Check, "Selected") },
                onClick = { open = false; studio.reply = outcome })
            HorizontalDivider()
            DropdownMenuItem(text = { Text("Reset scenario") }, enabled = studio.screen.canReset,
                onClick = { open = false; studio.send(Event.ResetStudio) })
        }
    }
}
