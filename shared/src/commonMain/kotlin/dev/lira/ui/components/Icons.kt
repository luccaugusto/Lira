package dev.lira.ui.components

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.unit.dp

// Material Symbols that are not in material-icons-core.

val MusicNote: ImageVector = materialIcon(
    "MusicNote",
    "M12 3v10.55c-.59-.34-1.27-.55-2-.55-2.21 0-4 1.79-4 4s1.79 4 4 4 4-1.79 4-4V7h4V3h-6z",
)

val PlaylistIcon: ImageVector = materialIcon(
    "QueueMusic",
    "M15 6H3v2h12V6zm0 4H3v2h12v-2zM3 16h8v-2H3v2zM17 6v8.18c-.31-.11-.65-.18-1-.18-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3V8h3V6h-5z",
)

val LibraryIcon: ImageVector = materialIcon(
    "LibraryMusic",
    "M20 2H8c-1.1 0-2 .9-2 2v12c0 1.1.9 2 2 2h12c1.1 0 2-.9 2-2V4c0-1.1-.9-2-2-2zm-2 5h-3v5.5c0 1.38-1.12 2.5-2.5 " +
        "2.5S10 13.88 10 12.5s1.12-2.5 2.5-2.5c.57 0 1.08.19 1.5.51V5h4v2zM4 6H2v14c0 1.1.9 2 2 2h14v-2H4V6z",
)

val PauseIcon: ImageVector = materialIcon("Pause", "M6 19h4V5H6v14zm8-14v14h4V5h-4z")

val SkipNextIcon: ImageVector = materialIcon("SkipNext", "M6 18l8.5-6L6 6v12zM16 6v12h2V6h-2z")

val SkipPreviousIcon: ImageVector = materialIcon("SkipPrevious", "M6 6h2v12H6zm3.5 6l8.5 6V6z")

val ShuffleIcon: ImageVector = materialIcon(
    "Shuffle",
    "M10.59 9.17L5.41 4 4 5.41l5.17 5.17 1.42-1.41zM14.5 4l2.04 2.04L4 18.59 5.41 20 17.96 7.46 20 9.5V4h-5.5zm.33 " +
        "9.41l-1.41 1.41 3.13 3.13L14.5 20H20v-5.5l-2.04 2.04-3.13-3.13z",
)

val RepeatIcon: ImageVector = materialIcon("Repeat", "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4z")

val RepeatOneIcon: ImageVector = materialIcon(
    "RepeatOne",
    "M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4zm-4-2V9h-1l-2 1v1h1.5v4H13z",
)

val DragHandleIcon: ImageVector = materialIcon("DragHandle", "M20 9H4v2h16V9zM4 15h16v-2H4v2z")

val DownloadIcon: ImageVector = materialIcon("Download", "M19 9h-4V3H9v6H5l7 7 7-7zM5 18v2h14v-2H5z")

val DownloadedIcon: ImageVector = materialIcon(
    "DownloadForOffline",
    "M12 2C6.49 2 2 6.49 2 12s4.49 10 10 10 10-4.49 10-10S17.51 2 12 2zm-1 8V6h2v4h3l-4 4-4-4h3zm6 7H7v-2h10v2z",
)

private fun materialIcon(name: String, path: String) = ImageVector.Builder(
    name = name,
    defaultWidth = 24.dp,
    defaultHeight = 24.dp,
    viewportWidth = 24f,
    viewportHeight = 24f,
).addPath(addPathNodes(path), fill = SolidColor(Color.Black)).build()
