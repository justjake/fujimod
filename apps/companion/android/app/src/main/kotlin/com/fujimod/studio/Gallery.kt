package com.fujimod.studio

import android.graphics.BitmapFactory
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.grid.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.fujimod.types.CameraPreview
import com.fujimod.types.PhotoInput
import com.fujimod.types.Shot

private val ratingColor = Color(0xffffd547)

@Composable
private fun Incoming(camera: CameraPreview, send: (PhotoInput) -> Unit) {
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
        val transfer = camera.transfer
        if (transfer == null) {
            Box(Modifier.size(8.dp).background(if (camera.connected) Color(0xff45d689) else Color.Gray, CircleShape))
            Text(camera.status, Modifier.padding(start = 8.dp), style = MaterialTheme.typography.bodyMedium)
        } else {
            Photo(transfer.photo, Modifier.size(48.dp, 42.dp).clip(RoundedCornerShape(8.dp)))
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                Text(camera.status, style = MaterialTheme.typography.titleSmall)
                Text(transfer.subtitle, style = MaterialTheme.typography.bodySmall, color = Color.LightGray)
            }
            val fraction by animateFloatAsState(transfer.fraction.toFloat(), tween(350), label = "Import")
            IconButton({ send(PhotoInput.Pause) }) {
                CircularProgressIndicator(progress = { fraction }, modifier = Modifier.size(36.dp),
                    strokeWidth = 3.dp, trackColor = Color.White.copy(alpha = .18f))
                if (transfer.paused) Icon(Icons.Default.PlayArrow, transfer.action)
                else Icon(painterResource(R.drawable.pause), transfer.action, Modifier.size(20.dp))
            }
        }
    }
}

@Composable
internal fun Dashboard(camera: CameraPreview, send: (PhotoInput) -> Unit) {
    val context = LocalContext.current
    val image = remember(camera.name) {
        context.assets.open("${camera.name}.png").use { BitmapFactory.decodeStream(it).asImageBitmap() }
    }
    Column(Modifier.verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally) {
        Incoming(camera, send)
        Image(image, null, Modifier.padding(horizontal = 18.dp, vertical = 24.dp)
            .heightIn(max = 255.dp).fillMaxWidth(), contentScale = ContentScale.Fit)
        Text("FUJIFILM ${camera.name}", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
        Surface(Modifier.padding(vertical = 24.dp), shape = RoundedCornerShape(22.dp)) {
            Column(Modifier.padding(horizontal = 18.dp)) {
                for ((label, value) in listOf("Connection" to camera.link, "Transfer" to camera.service, "Location" to camera.location)) {
                    if (label != "Connection") HorizontalDivider(color = Color(0xff333337))
                    Row(Modifier.fillMaxWidth().padding(vertical = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(label, Modifier.weight(0.4f))
                        Text(value, Modifier.weight(0.6f), color = Color.LightGray,
                            textAlign = androidx.compose.ui.text.style.TextAlign.End,
                            style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }
        }
    }
}

@Composable
internal fun Gallery(camera: CameraPreview, send: (PhotoInput) -> Unit) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val columns = if (maxWidth >= 650.dp) 4 else 2
        Column(Modifier.fillMaxSize()) {
            LazyVerticalGrid(GridCells.Fixed(columns), Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(2.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    Column {
                        Box(Modifier.padding(horizontal = 18.dp)) { Heading("Review") }
                        LazyRow(contentPadding = PaddingValues(horizontal = 14.dp),
                            horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                            items(camera.filters) { name ->
                                FilterChip(camera.filter == name, { send(PhotoInput.Filter(name)) },
                                    label = { Text(name) }, shape = CircleShape)
                            }
                        }
                    }
                }
                if (camera.days.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) {
                    Text("No photos", Modifier.padding(20.dp), color = Color.LightGray)
                }
                for (day in camera.days) {
                    item(span = { GridItemSpan(maxLineSpan) }) {
                        Row(Modifier.padding(horizontal = 18.dp, vertical = 12.dp)) {
                            Text(day.date, Modifier.weight(1f), fontWeight = FontWeight.SemiBold)
                            Text(day.count, color = Color.LightGray, style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                    items(day.shots, key = { it.id.toLong() }) { shot ->
                        FrameTile(shot, camera.selecting) { send(PhotoInput.Tap(shot.id)) }
                    }
                }
            }
            if (camera.transfer != null) {
                Box(Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) { Incoming(camera, send) }
            }
            if (camera.selecting) {
                var confirmingTrash by remember(camera.name) { mutableStateOf(false) }
                val confirmation = camera.trashConfirmation
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                    TextButton({ send(PhotoInput.SelectVisible) }, enabled = camera.days.isNotEmpty()) {
                        Text("Select All")
                    }
                    Button({ send(PhotoInput.Download) }, enabled = camera.canImport) { Text(camera.importTitle) }
                    IconButton({ confirmingTrash = true }, enabled = confirmation != null) {
                        Icon(Icons.Default.Delete, "Trash")
                    }
                }
                if (confirmingTrash && confirmation != null) {
                    AlertDialog(
                        onDismissRequest = { confirmingTrash = false },
                        title = { Text(confirmation) },
                        confirmButton = {
                            TextButton({
                                confirmingTrash = false
                                send(PhotoInput.Trash)
                            }) { Text("Delete", color = MaterialTheme.colorScheme.error) }
                        },
                        dismissButton = { TextButton({ confirmingTrash = false }) { Text("Cancel") } }
                    )
                }
            } else if (camera.transfer == null) {
                FilledTonalButton({ send(PhotoInput.Download) },
                    modifier = Modifier.align(Alignment.CenterHorizontally).padding(vertical = 6.dp),
                    enabled = camera.canImport) { Text(camera.importTitle) }
            }
        }
    }
}

@Composable
private fun FrameTile(shot: Shot, selecting: Boolean, tap: () -> Unit) {
    Box(Modifier.fillMaxWidth().aspectRatio(1.5f).clickable(onClick = tap)) {
        Photo(shot.photo, Modifier.matchParentSize())
        Column(Modifier.matchParentSize().background(Brush.verticalGradient(
            listOf(Color.Black.copy(alpha = .45f), Color.Transparent, Color.Black.copy(alpha = .75f))
        )).padding(9.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (shot.saved) Text("✓ Saved", Modifier.background(Color.Black.copy(alpha = .45f), CircleShape)
                    .padding(horizontal = 7.dp, vertical = 3.dp), style = MaterialTheme.typography.labelSmall)
                Spacer(Modifier.weight(1f))
                if (shot.protected) Icon(Icons.Default.Lock, "Protected", Modifier.size(17.dp))
                if (selecting) {
                    if (shot.selected) Icon(Icons.Default.CheckCircle, "Selected", tint = MaterialTheme.colorScheme.primary)
                    else Text("◯")
                }
            }
            Spacer(Modifier.weight(1f))
            Row {
                Text(shot.filename, Modifier.weight(1f), style = MaterialTheme.typography.labelSmall)
                Text("★".repeat(shot.rating.toInt()), style = MaterialTheme.typography.labelSmall,
                    color = ratingColor)
            }
        }
    }
}

@Composable
internal fun InspectShot(shot: Shot, send: (PhotoInput) -> Unit) {
    Column(Modifier.widthIn(max = 760.dp).verticalScroll(rememberScrollState()),
        horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth().padding(horizontal = 18.dp)) { Heading(shot.filename) }
        Photo(shot.photo, Modifier.fillMaxWidth().aspectRatio(1.5f))
        Row(Modifier.padding(vertical = 20.dp)) {
            for (n in 1..5) IconButton({ send(PhotoInput.Rate(n.toUByte())) }) {
                Icon(Icons.Default.Star, "$n stars",
                    tint = if (n <= shot.rating.toInt()) ratingColor else Color.Gray)
            }
        }
        FilterChip(shot.protected, { send(PhotoInput.Protect) },
            label = { Text(if (shot.protected) "Unprotect" else "Protect") })
    }
}
