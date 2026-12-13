package com.fujimod.studio

import android.graphics.BitmapFactory
import androidx.core.net.toUri
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.fujimod.types.Browser
import com.fujimod.types.Detail
import com.fujimod.types.Event
import com.fujimod.types.Field
import com.fujimod.types.LibraryEvent
import com.fujimod.types.Screen

private val panel = RoundedCornerShape(20.dp)
private val muted = Color(0xffb7b7bd)

@Composable
internal fun Photo(id: UInt?, modifier: Modifier) {
    val context = LocalContext.current
    if (id == null) {
        Box(modifier.background(Color.DarkGray), contentAlignment = Alignment.Center) {
            Icon(Icons.Default.Star, null)
        }
    } else {
        val image = remember(id) {
            context.assets.open("$id.webp").use { BitmapFactory.decodeStream(it).asImageBitmap() }
        }
        Image(image, null, modifier, contentScale = ContentScale.Crop)
    }
}

@Composable
internal fun Favorites(screen: Screen, send: (Event) -> Unit, library: (LibraryEvent) -> Unit) {
    Surface(onClick = { send(Event.OpenLibrary) }, shape = panel) {
        Row(Modifier.padding(18.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Library", Modifier.weight(1f))
            Text(screen.settings.total.toString(), color = muted)
        }
    }
    Text("Custom settings", Modifier.padding(vertical = 16.dp), color = muted)
    LazyVerticalGrid(GridCells.Adaptive(154.dp), horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        items(screen.favorites, key = { it.slot }) { item ->
            Surface(shape = RoundedCornerShape(16.dp), enabled = item.id != null,
                onClick = { item.id?.let { library(LibraryEvent.Open(it)) } }) {
                Row(Modifier.padding(9.dp), verticalAlignment = Alignment.CenterVertically) {
                    Photo(item.photo, Modifier.size(44.dp).clip(RoundedCornerShape(10.dp)))
                    Column(Modifier.padding(start = 8.dp)) {
                        Text(item.slot, style = MaterialTheme.typography.labelMedium,
                            color = if (screen.current != null && screen.current == item.id)
                                currentSettingColor else muted)
                        Text(item.value, style = MaterialTheme.typography.bodyMedium)
                    }
                }
            }
        }
    }
}

@Composable
internal fun Collection(browser: Browser, library: (LibraryEvent) -> Unit) {
    Heading("Library")
    OutlinedTextField(browser.query, { library(LibraryEvent.Search(it)) },
        Modifier.fillMaxWidth(), singleLine = true, shape = panel,
        leadingIcon = { Icon(Icons.Default.Search, null) },
        placeholder = { Text("Name, film or author") })
    LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp),
        contentPadding = PaddingValues(vertical = 8.dp)) {
        items(browser.filters) { filter ->
            FilterChip(browser.filter == filter, { library(LibraryEvent.Filter(filter)) },
                label = { Text(filter) }, shape = panel)
        }
    }
    if (browser.rows.isEmpty()) Text("No custom settings", color = muted)
    LazyColumn {
        items(browser.rows, key = { it.id.toLong() }) { item ->
            Row(Modifier.fillMaxWidth().clickable { library(LibraryEvent.Open(item.id)) }
                .padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Photo(item.photo, Modifier.size(54.dp).clip(RoundedCornerShape(12.dp)))
                Column(Modifier.padding(horizontal = 12.dp).weight(1f)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(item.title, Modifier.weight(1f, fill = false), fontWeight = FontWeight.Medium)
                        if (item.protected) Icon(Icons.Default.Lock, "Protected",
                            Modifier.padding(start = 6.dp).size(14.dp), tint = muted)
                    }
                    Text(item.subtitle, style = MaterialTheme.typography.bodySmall, color = muted)
                }
                if (item.current) Icon(Icons.Default.Check, "Current", tint = currentSettingColor)
                Icon(painterResource(R.drawable.phone), "On phone", Modifier.size(19.dp), tint = muted)
                Spacer(Modifier.width(8.dp))
                if (item.onCamera) Icon(painterResource(R.drawable.camera), "On camera", Modifier.size(20.dp))
                else Spacer(Modifier.width(20.dp))
            }
            HorizontalDivider(Modifier.padding(start = 66.dp), color = Color(0xff252527))
        }
    }
}

@Composable
internal fun Setting(screen: Screen, detail: Detail, send: (Event) -> Unit, library: (LibraryEvent) -> Unit) {
    detail.photo?.let { Photo(it, Modifier.fillMaxWidth().aspectRatio(2.05f).clip(panel)) }
    if (detail.credit.isNotEmpty()) Text(detail.credit, Modifier.padding(vertical = 12.dp),
        color = muted, style = MaterialTheme.typography.bodyMedium)
    screen.apply?.let { action ->
        val size = Modifier.fillMaxWidth().heightIn(min = 50.dp)
        val label: @Composable RowScope.() -> Unit = {
            if (!action.enabled) {
                CircularProgressIndicator(Modifier.size(16.dp), color = LocalContentColor.current)
                Spacer(Modifier.width(8.dp))
            } else if (action.current) {
                Icon(Icons.Default.Check, null)
                Spacer(Modifier.width(8.dp))
            }
            Text(action.title)
        }
        if (action.current) {
            OutlinedButton({ send(action.event) },
                size.semantics { onClick(label = "Clear current setting", action = null) },
                enabled = action.enabled, content = label)
        } else {
            Button({ send(action.event) }, size, enabled = action.enabled, content = label)
        }
    }
    for (message in listOfNotNull(screen.issue, screen.settings.error)) {
        Text(message, Modifier.padding(top = 12.dp), color = Color(0xffffa255))
    }
    if (detail.description.isNotEmpty()) Text(detail.description, Modifier.padding(top = 12.dp))
    Surface(Modifier.fillMaxWidth().padding(vertical = 18.dp), shape = panel) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
            detail.fields.forEachIndexed { index, field ->
                if (index > 0) HorizontalDivider(color = Color(0xff303033))
                FieldRow(field) { library(LibraryEvent.Change(field.key, it)) }
            }
        }
    }
    detail.export?.let { Sharing(it) }
    Spacer(Modifier.height(20.dp))
}

@Composable
private fun FieldRow(field: Field, change: (String) -> Unit) {
    var open by remember(field.key) { mutableStateOf(false) }
    if (field.editable && field.choices.isEmpty()) {
        TextField(field.value, change, Modifier.fillMaxWidth(), singleLine = true,
            label = { Text(field.label) })
    } else {
        Row(Modifier.fillMaxWidth().heightIn(min = 52.dp)
            .clickable(enabled = field.editable) { open = true },
            verticalAlignment = Alignment.CenterVertically) {
            Text(field.label, Modifier.weight(1f))
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                val source = if (field.key == "source_url") field.value.toUri() else null
                val host = source?.host
                if (host != null && source.scheme in setOf("https", "http")) {
                    val handler = LocalUriHandler.current
                    TextButton({ handler.openUri(field.value) }) { Text(host) }
                } else Text(field.display, color = if (field.editable) MaterialTheme.colorScheme.primary else muted)
                DropdownMenu(open, { open = false }) {
                    for (choice in field.choices) DropdownMenuItem(text = { Text(choice.title) },
                        onClick = { open = false; change(choice.value) })
                }
            }
        }
    }
}
