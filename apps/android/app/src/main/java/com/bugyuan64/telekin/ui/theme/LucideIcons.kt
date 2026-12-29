package com.bugyuan64.telekin.ui.theme

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

/**
 * Lucide 线性图标集（来自 Iconify `lucide` 图标库，通过本地 @iconify-json/lucide 生成）。
 * 统一 24x24 viewBox、2px 圆头描边，供手绘墨线极简界面使用。
 */
object LucideIcons {
    private fun build(name: String, vararg paths: Pair<String, Boolean>): ImageVector =
        ImageVector.Builder(
            name = name,
            defaultWidth = 24.dp,
            defaultHeight = 24.dp,
            viewportWidth = 24f,
            viewportHeight = 24f,
        ).apply {
            paths.forEach { (d, filled) ->
                addPath(
                    pathData = addPathNodes(d),
                    fill = if (filled) SolidColor(Color.Black) else null,
                    stroke = if (filled) null else SolidColor(Color.Black),
                    strokeLineWidth = 2f,
                    strokeLineCap = StrokeCap.Round,
                    strokeLineJoin = StrokeJoin.Round,
                )
            }
        }.build()

    val Settings: ImageVector by lazy { build("Settings", "M9.671 4.136a2.34 2.34 0 0 1 4.659 0a2.34 2.34 0 0 0 3.319 1.915a2.34 2.34 0 0 1 2.33 4.033a2.34 2.34 0 0 0 0 3.831a2.34 2.34 0 0 1-2.33 4.033a2.34 2.34 0 0 0-3.319 1.915a2.34 2.34 0 0 1-4.659 0a2.34 2.34 0 0 0-3.32-1.915a2.34 2.34 0 0 1-2.33-4.033a2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915" to false, "M 9 12 a 3 3 0 1 0 6 0 a 3 3 0 1 0 -6 0 Z" to false) }
    val Minus: ImageVector by lazy { build("Minus", "M5 12h14" to false) }
    val X: ImageVector by lazy { build("X", "M18 6L6 18M6 6l12 12" to false) }
    val QrCode: ImageVector by lazy { build("QrCode", "M 4 3 H 7 A 1 1 0 0 1 8 4 V 7 A 1 1 0 0 1 7 8 H 4 A 1 1 0 0 1 3 7 V 4 A 1 1 0 0 1 4 3 Z" to false, "M 17 3 H 20 A 1 1 0 0 1 21 4 V 7 A 1 1 0 0 1 20 8 H 17 A 1 1 0 0 1 16 7 V 4 A 1 1 0 0 1 17 3 Z" to false, "M 4 16 H 7 A 1 1 0 0 1 8 17 V 20 A 1 1 0 0 1 7 21 H 4 A 1 1 0 0 1 3 20 V 17 A 1 1 0 0 1 4 16 Z" to false, "M21 16h-3a2 2 0 0 0-2 2v3m5 0v.01M12 7v3a2 2 0 0 1-2 2H7m-4 0h.01M12 3h.01M12 16v.01M16 12h1m4 0v.01M12 21v-1" to false) }
    val ScanLine: ImageVector by lazy { build("ScanLine", "M3 7V5a2 2 0 0 1 2-2h2m10 0h2a2 2 0 0 1 2 2v2m0 10v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2m4-5h10" to false) }
    val RefreshCw: ImageVector by lazy { build("RefreshCw", "M3 12a9 9 0 0 1 9-9a9.75 9.75 0 0 1 6.74 2.74L21 8" to false, "M21 3v5h-5m5 4a9 9 0 0 1-9 9a9.75 9.75 0 0 1-6.74-2.74L3 16" to false, "M8 16H3v5" to false) }
    val Copy: ImageVector by lazy { build("Copy", "M 10 8 H 20 A 2 2 0 0 1 22 10 V 20 A 2 2 0 0 1 20 22 H 10 A 2 2 0 0 1 8 20 V 10 A 2 2 0 0 1 10 8 Z" to false, "M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" to false) }
    val Check: ImageVector by lazy { build("Check", "M20 6L9 17l-5-5" to false) }
    val CircleCheck: ImageVector by lazy { build("CircleCheck", "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false, "m16 9l-5.5 5.5L8 12" to false) }
    val CircleExclamationPoint: ImageVector by lazy { build("CircleExclamationPoint", "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false, "M12 8v4m0 4h.01" to false) }
    val TriangleExclamationPoint: ImageVector by lazy { build("TriangleExclamationPoint", "m21.73 18l-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3M12 9v4m0 4h.01" to false) }
    val Monitor: ImageVector by lazy { build("Monitor", "M 4 3 H 20 A 2 2 0 0 1 22 5 V 15 A 2 2 0 0 1 20 17 H 4 A 2 2 0 0 1 2 15 V 5 A 2 2 0 0 1 4 3 Z" to false, "M8 21h8m-4-4v4" to false) }
    val MonitorSmartphone: ImageVector by lazy { build("MonitorSmartphone", "M18 8V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h8m-2 4v-3.96v3.15M7 19h5" to false, "M 18 12 H 20 A 2 2 0 0 1 22 14 V 20 A 2 2 0 0 1 20 22 H 18 A 2 2 0 0 1 16 20 V 14 A 2 2 0 0 1 18 12 Z" to false) }
    val Plug: ImageVector by lazy { build("Plug", "M12 22v-5m3-9V2m2 6a1 1 0 0 1 1 1v4a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1zM9 8V2" to false) }
    val Folder: ImageVector by lazy { build("Folder", "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" to false) }
    val FolderOpen: ImageVector by lazy { build("FolderOpen", "m6 14l1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2" to false) }
    val Trash: ImageVector by lazy { build("Trash", "M10 11v6m4-6v6m5-11v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2" to false) }
    val LoaderCircle: ImageVector by lazy { build("LoaderCircle", "M21 12a9 9 0 1 1-6.219-8.56" to false) }
    val ChevronDown: ImageVector by lazy { build("ChevronDown", "m6 9l6 6l6-6" to false) }
    val ChevronUp: ImageVector by lazy { build("ChevronUp", "m18 15l-6-6l-6 6" to false) }
    val Info: ImageVector by lazy { build("Info", "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false, "M12 16v-4m0-4h.01" to false) }
    val Clipboard: ImageVector by lazy { build("Clipboard", "M 9 2 H 15 A 1 1 0 0 1 16 3 V 5 A 1 1 0 0 1 15 6 H 9 A 1 1 0 0 1 8 5 V 3 A 1 1 0 0 1 9 2 Z" to false, "M16 4h2a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h2" to false) }
    val Sparkles: ImageVector by lazy { build("Sparkles", "M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594zM20 2v4m2-2h-4" to false, "M 2 20 a 2 2 0 1 0 4 0 a 2 2 0 1 0 -4 0 Z" to false) }
    val MousePointer2: ImageVector by lazy { build("MousePointer2", "M4.037 4.688a.495.495 0 0 1 .651-.651l16 6.5a.5.5 0 0 1-.063.947l-6.124 1.58a2 2 0 0 0-1.438 1.435l-1.579 6.126a.5.5 0 0 1-.947.063z" to false) }
    val Mouse: ImageVector by lazy { build("Mouse", "M 12 2 H 12 A 7 7 0 0 1 19 9 V 15 A 7 7 0 0 1 12 22 H 12 A 7 7 0 0 1 5 15 V 9 A 7 7 0 0 1 12 2 Z" to false, "M12 6v4" to false) }
    val Hand: ImageVector by lazy { build("Hand", "M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2m0 4V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2m0 4.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8" to false, "M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15" to false) }
    val ArrowLeft: ImageVector by lazy { build("ArrowLeft", "m12 19l-7-7l7-7m7 7H5" to false) }
    val ArrowRight: ImageVector by lazy { build("ArrowRight", "M5 12h14m-7-7l7 7l-7 7" to false) }
    val ArrowUp: ImageVector by lazy { build("ArrowUp", "m5 12l7-7l7 7m-7 7V5" to false) }
    val ArrowDown: ImageVector by lazy { build("ArrowDown", "M12 5v14m7-7l-7 7l-7-7" to false) }
    val Move: ImageVector by lazy { build("Move", "M12 2v20m3-3l-3 3l-3-3M19 9l3 3l-3 3M2 12h20M5 9l-3 3l3 3M9 5l3-3l3 3" to false) }
    val RotateCcw: ImageVector by lazy { build("RotateCcw", "M3 12a9 9 0 1 0 9-9a9.75 9.75 0 0 0-6.74 2.74L3 8" to false, "M3 3v5h5" to false) }
    val Send: ImageVector by lazy { build("Send", "M14.536 21.686a.5.5 0 0 0 .937-.024l6.5-19a.496.496 0 0 0-.635-.635l-19 6.5a.5.5 0 0 0-.024.937l7.93 3.18a2 2 0 0 1 1.112 1.11zm7.318-19.539l-10.94 10.939" to false) }
    val Keyboard: ImageVector by lazy { build("Keyboard", "M10 8h.01M12 12h.01M14 8h.01M16 12h.01M18 8h.01M6 8h.01M7 16h10m-9-4h.01" to false, "M 4 4 H 20 A 2 2 0 0 1 22 6 V 18 A 2 2 0 0 1 20 20 H 4 A 2 2 0 0 1 2 18 V 6 A 2 2 0 0 1 4 4 Z" to false) }
    val Volume2: ImageVector by lazy { build("Volume2", "M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298zM16 9a5 5 0 0 1 0 6m3.364 3.364a9 9 0 0 0 0-12.728" to false) }
    val VolumeX: ImageVector by lazy { build("VolumeX", "M11 4.702a.7.7 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.7.7 0 0 0 11 19.298zm5.5 9.798l5-5m-5 0l5 5" to false) }
    val Eye: ImageVector by lazy { build("Eye", "M2.062 12.348a1 1 0 0 1 0-.696a10.75 10.75 0 0 1 19.876 0a1 1 0 0 1 0 .696a10.75 10.75 0 0 1-19.876 0" to false, "M 9 12 a 3 3 0 1 0 6 0 a 3 3 0 1 0 -6 0 Z" to false) }
    val EyeOff: ImageVector by lazy { build("EyeOff", "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575a1 1 0 0 1 0 .696a10.8 10.8 0 0 1-1.444 2.49m-6.41-.679a3 3 0 0 1-4.242-4.242" to false, "M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151a1 1 0 0 1 0-.696a10.75 10.75 0 0 1 4.446-5.143M2 2l20 20" to false) }
    val Maximize2: ImageVector by lazy { build("Maximize2", "M15 3h6v6m0-6l-7 7M3 21l7-7m-1 7H3v-6" to false) }
    val Minimize2: ImageVector by lazy { build("Minimize2", "m14 10l7-7m-1 7h-6V4M3 21l7-7m-6 0h6v6" to false) }
    val FileText: ImageVector by lazy { build("FileText", "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z" to false, "M14 2v5a1 1 0 0 0 1 1h5M10 9H8m8 4H8m8 4H8" to false) }
    val FileUp: ImageVector by lazy { build("FileUp", "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z" to false, "M14 2v5a1 1 0 0 0 1 1h5m-8 4v6m3-3l-3-3l-3 3" to false) }
    val Play: ImageVector by lazy { build("Play", "M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998a2 2 0 0 1 .003 3.458l-12 7A2 2 0 0 1 5 19z" to false) }
    val Bot: ImageVector by lazy { build("Bot", "M12 8V4H8" to false, "M 6 8 H 18 A 2 2 0 0 1 20 10 V 18 A 2 2 0 0 1 18 20 H 6 A 2 2 0 0 1 4 18 V 10 A 2 2 0 0 1 6 8 Z" to false, "M2 14h2m16 0h2m-7-1v2m-6-2v2" to false) }
    val SlidersHorizontal: ImageVector by lazy { build("SlidersHorizontal", "M10 5H3m9 14H3M14 3v4m2 10v4m5-9h-9m9 7h-5m5-14h-7m-6 5v4m0-2H3" to false) }
    val ShieldCheck: ImageVector by lazy { build("ShieldCheck", "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z" to false, "m9 12l2 2l4-4" to false) }
    val Flashlight: ImageVector by lazy { build("Flashlight", "M12 13v1m5-12a1 1 0 0 1 1 1v4a3 3 0 0 1-.6 1.8l-.6.8A4 4 0 0 0 16 12v8a2 2 0 0 1-2 2h-4a2 2 0 0 1-2-2v-8a4 4 0 0 0-.8-2.4l-.6-.8A3 3 0 0 1 6 7V3a1 1 0 0 1 1-1zM6 6h12" to false) }
    val FlashlightOff: ImageVector by lazy { build("FlashlightOff", "M11.652 6H18m-6 7v1m4 2v4a2 2 0 0 1-2 2h-4a2 2 0 0 1-2-2v-8a4 4 0 0 0-.8-2.4l-.6-.8A3 3 0 0 1 6 7V6M2 2l20 20M7.649 2H17a1 1 0 0 1 1 1v4a3 3 0 0 1-.6 1.8l-.6.8a4 4 0 0 0-.55 1.007" to false) }
    val CircleDot: ImageVector by lazy { build("CircleDot", "M 11 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false) }
    val CircleX: ImageVector by lazy { build("CircleX", "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false, "m15 9l-6 6m0-6l6 6" to false) }
    val PhoneOff: ImageVector by lazy { build("PhoneOff", "M10.1 13.9a14 14 0 0 0 3.732 2.668a1 1 0 0 0 1.213-.303l.355-.465A2 2 0 0 1 17 15h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2a18 18 0 0 1-12.728-5.272M22 2L2 22m2.76-8.418A18 18 0 0 1 2 4a2 2 0 0 1 2-2h3a2 2 0 0 1 2 2v3a2 2 0 0 1-.8 1.6l-.468.351a1 1 0 0 0-.292 1.233a14 14 0 0 0 .244.473" to false) }
    val Touchpad: ImageVector by lazy { build("Touchpad", "M 4 4 H 20 A 2 2 0 0 1 22 6 V 18 A 2 2 0 0 1 20 20 H 4 A 2 2 0 0 1 2 18 V 6 A 2 2 0 0 1 4 4 Z" to false, "M2 14h20m-10 6v-6" to false) }
    val Grip: ImageVector by lazy { build("Grip", "M 11 5 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 18 5 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 4 5 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 11 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 18 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 4 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 11 19 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 18 19 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 4 19 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false) }
    val Crosshair: ImageVector by lazy { build("Crosshair", "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false, "M22 12h-4M6 12H2m10-6V2m0 20v-4" to false) }
    val Ellipsis: ImageVector by lazy { build("Ellipsis", "M 11 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 18 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false, "M 4 12 a 1 1 0 1 0 2 0 a 1 1 0 1 0 -2 0 Z" to false) }
    val Image: ImageVector by lazy { build("Image", "M 5 3 H 19 A 2 2 0 0 1 21 5 V 19 A 2 2 0 0 1 19 21 H 5 A 2 2 0 0 1 3 19 V 5 A 2 2 0 0 1 5 3 Z" to false, "M 7 9 a 2 2 0 1 0 4 0 a 2 2 0 1 0 -4 0 Z" to false, "m21 15l-3.086-3.086a2 2 0 0 0-2.828 0L6 21" to false) }
    val Signal: ImageVector by lazy { build("Signal", "M2 20h.01M7 20v-4m5 4v-8m5 8V8m5-4v16" to false) }
    val Laptop: ImageVector by lazy { build("Laptop", "M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2zm2.054 10.987H3.946" to false) }
    val Activity: ImageVector by lazy { build("Activity", "M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2" to false) }
    val Zap: ImageVector by lazy { build("Zap", "M15.914 4a1.5 1.5 0 0 0-2.474-1.561l-9 9A1.5 1.5 0 0 0 5.5 14h4.002a.5.5 0 0 1 .471.666L8.086 20a1.5 1.5 0 0 0 2.475 1.56l9-9A1.5 1.5 0 0 0 18.5 10h-3.997a.5.5 0 0 1-.472-.667z" to false) }
    val List: ImageVector by lazy { build("List", "M3 5h.01M3 12h.01M3 19h.01M8 5h13M8 12h13M8 19h13" to false) }
    val MousePointerClick: ImageVector by lazy { build("MousePointerClick", "M14 4.1L12 6M5.1 8l-2.9-.8M6 12l-1.9 2M7.2 2.2L8 5.1m1.037 4.59a.498.498 0 0 1 .653-.653l11 4.5a.5.5 0 0 1-.074.949l-4.349 1.041a1 1 0 0 0-.74.739l-1.04 4.35a.5.5 0 0 1-.95.074z" to false) }
    val ScrollText: ImageVector by lazy { build("ScrollText", "M15 12h-5m5-4h-5m9 9V5a2 2 0 0 0-2-2H4" to false, "M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3" to false) }
    val PanelRight: ImageVector by lazy { build("PanelRight", "M 5 3 H 19 A 2 2 0 0 1 21 5 V 19 A 2 2 0 0 1 19 21 H 5 A 2 2 0 0 1 3 19 V 5 A 2 2 0 0 1 5 3 Z" to false, "M15 3v18" to false) }
    val MouseLeft: ImageVector by lazy { build("MouseLeft", "M12 7.318V10m-7 0v5a7 7 0 0 0 14 0V9c0-3.527-2.608-6.515-6-7" to false, "M 5 4 a 2 2 0 1 0 4 0 a 2 2 0 1 0 -4 0 Z" to false) }
    val MouseRight: ImageVector by lazy { build("MouseRight", "M12 7.318V10m7 0v5a7 7 0 0 1-14 0V9c0-3.527 2.608-6.515 6-7" to false, "M 15 4 a 2 2 0 1 0 4 0 a 2 2 0 1 0 -4 0 Z" to false) }
    val Slash: ImageVector by lazy { build("Slash", "M22 2L2 22" to false) }
    val Palette: ImageVector by lazy { build("Palette", "M12 22a1 1 0 0 1 0-20a10 9 0 0 1 10 9a5 5 0 0 1-5 5h-2.25a1.75 1.75 0 0 0-1.4 2.8l.3.4a1.75 1.75 0 0 1-1.4 2.8z" to false, "M 13 6.5 a 0.5 0.5 0 1 0 1 0 a 0.5 0.5 0 1 0 -1 0 Z" to true, "M 17 10.5 a 0.5 0.5 0 1 0 1 0 a 0.5 0.5 0 1 0 -1 0 Z" to true, "M 6 12.5 a 0.5 0.5 0 1 0 1 0 a 0.5 0.5 0 1 0 -1 0 Z" to true, "M 8 7.5 a 0.5 0.5 0 1 0 1 0 a 0.5 0.5 0 1 0 -1 0 Z" to true) }
    val Type: ImageVector by lazy { build("Type", "M12 4v16M4 7V5a1 1 0 0 1 1-1h14a1 1 0 0 1 1 1v2M9 20h6" to false) }
    val Sun: ImageVector by lazy { build("Sun", "M 8 12 a 4 4 0 1 0 8 0 a 4 4 0 1 0 -8 0 Z" to false, "M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32l1.41 1.41M2 12h2m16 0h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" to false) }
    val Moon: ImageVector by lazy { build("Moon", "M20.985 12.486a9 9 0 1 1-9.473-9.472c.405-.022.617.46.402.803a6 6 0 0 0 8.268 8.268c.344-.215.825-.004.803.401" to false) }
    val Camera: ImageVector by lazy { build("Camera", "M13.997 4a2 2 0 0 1 1.76 1.05l.486.9A2 2 0 0 0 18.003 7H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2h1.997a2 2 0 0 0 1.759-1.048l.489-.904A2 2 0 0 1 10.004 4z" to false, "M 9 13 a 3 3 0 1 0 6 0 a 3 3 0 1 0 -6 0 Z" to false) }
    val Mic: ImageVector by lazy { build("Mic", "M12 19v3m7-12v2a7 7 0 0 1-14 0v-2" to false, "M 12 2 H 12 A 3 3 0 0 1 15 5 V 12 A 3 3 0 0 1 12 15 H 12 A 3 3 0 0 1 9 12 V 5 A 3 3 0 0 1 12 2 Z" to false) }
    val MicOff: ImageVector by lazy { build("MicOff", "M12 19v3m3-12.66V5a3 3 0 0 0-5.68-1.33m7.63 13.28A7 7 0 0 1 5 12v-2m13.89 3.23A7 7 0 0 0 19 12v-2M2 2l20 20" to false, "M9 9v3a3 3 0 0 0 5.12 2.12" to false) }
    val ArrowUpDown: ImageVector by lazy { build("ArrowUpDown", "m21 16l-4 4l-4-4m4 4V4M3 8l4-4l4 4M7 4v16" to false) }
    val ArrowLeftRight: ImageVector by lazy { build("ArrowLeftRight", "m16 3l4 4l-4 4M20 7H4m4 14l-4-4l4-4m-4 4h16" to false) }
    val Network: ImageVector by lazy { build("Network", "M 17 16 H 21 A 1 1 0 0 1 22 17 V 21 A 1 1 0 0 1 21 22 H 17 A 1 1 0 0 1 16 21 V 17 A 1 1 0 0 1 17 16 Z" to false, "M 3 16 H 7 A 1 1 0 0 1 8 17 V 21 A 1 1 0 0 1 7 22 H 3 A 1 1 0 0 1 2 21 V 17 A 1 1 0 0 1 3 16 Z" to false, "M 10 2 H 14 A 1 1 0 0 1 15 3 V 7 A 1 1 0 0 1 14 8 H 10 A 1 1 0 0 1 9 7 V 3 A 1 1 0 0 1 10 2 Z" to false, "M5 16v-3a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v3m-7-4V8" to false) }
    val Box: ImageVector by lazy { build("Box", "M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z" to false, "m3.3 7l8.7 5l8.7-5M12 22V12" to false) }
    val CircleStop: ImageVector by lazy { build("CircleStop", "M 2 12 a 10 10 0 1 0 20 0 a 10 10 0 1 0 -20 0 Z" to false, "M 10 9 H 14 A 1 1 0 0 1 15 10 V 14 A 1 1 0 0 1 14 15 H 10 A 1 1 0 0 1 9 14 V 10 A 1 1 0 0 1 10 9 Z" to false) }
    val Scaling: ImageVector by lazy { build("Scaling", "M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7" to false, "M14 15H9v-5m7-7h5v5m0-5L9 15" to false) }
    val CornerDownLeft: ImageVector by lazy { build("CornerDownLeft", "M20 4v7a4 4 0 0 1-4 4H4" to false, "m9 10l-5 5l5 5" to false) }
}
