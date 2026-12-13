package com.fujimod.studio

import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import androidx.core.graphics.scale
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import com.fujimod.types.Export
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import java.io.File

private fun share(context: Context, file: File, mime: String) {
    val uri = FileProvider.getUriForFile(context, "com.fujimod.studio.share", file)
    val send = Intent(Intent.ACTION_SEND).apply {
        type = mime
        putExtra(Intent.EXTRA_STREAM, uri)
        clipData = ClipData.newUri(context.contentResolver, file.name, uri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    context.startActivity(Intent.createChooser(send, null))
}

private fun renderCode(link: String): Bitmap {
    val matrix = QRCodeWriter().encode(link, BarcodeFormat.QR_CODE, 0, 0)
    val n = matrix.width
    val pixels = IntArray(n * n) { if (matrix[it % n, it / n]) 0xff000000.toInt() else -1 }
    return Bitmap.createBitmap(pixels, n, n, Bitmap.Config.ARGB_8888)
}

@Composable
internal fun Sharing(export: Export) {
    val context = LocalContext.current
    val code = remember(export.link) { export.link?.let(::renderCode) }
    val folder = File(context.cacheDir, "share")
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        if (code != null) OutlinedButton({
            folder.mkdirs()
            val file = File(folder, export.filename.substringBeforeLast('.') + ".png")
            val size = code.width * 12
            file.outputStream().use { code.scale(size, size, false)
                .compress(Bitmap.CompressFormat.PNG, 100, it) }
            share(context, file, "image/png")
        }, Modifier.weight(1f)) { Text("Share QR") }
        OutlinedButton({
            folder.mkdirs()
            val file = File(folder, export.filename)
            file.writeText(export.content)
            share(context, file, "application/json")
        }, Modifier.weight(1f)) { Text("Share JSON") }
    }
    if (code != null) Image(code.asImageBitmap(), "Custom setting QR code",
        Modifier.padding(top = 12.dp).fillMaxWidth().aspectRatio(1f), filterQuality = FilterQuality.None)
}
