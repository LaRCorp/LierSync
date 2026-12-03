// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only
package org.larevole.liersync.ui

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import org.larevole.liersync.nativebridge.ComparisonItemDto
import org.larevole.liersync.nativebridge.FolderSyncProgressDto
import org.larevole.liersync.nativebridge.FtpServerStatusDto
import org.larevole.liersync.nativebridge.LierSyncNative
import org.larevole.liersync.nativebridge.SavedSyncCheckpointDto
import org.larevole.liersync.service.LierSyncService
import org.larevole.liersync.service.LierSyncState
import org.larevole.liersync.service.tr
import java.io.File

private val StatusGreen = Color(0xFF4CD187)
private val StatusBlue = Color(0xFF61AEFA)
private val StatusAmber = Color(0xFFEBAD38)
private val StatusRed = Color(0xFFF25C5C)

private fun defaultStoragePath(context: android.content.Context, sub: String = ""): String {
    @Suppress("DEPRECATION")
    val ext = Environment.getExternalStorageDirectory()
    val dir = when {
        sub.isNotBlank() -> {
            val pub = File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                sub
            )
            if ((pub.exists() || pub.mkdirs()) && pub.canWrite()) pub
            else File(context.getExternalFilesDir(null) ?: context.filesDir, sub).apply { mkdirs() }
        }
        ext.exists() -> ext
        else -> context.filesDir
    }
    return dir.absolutePath
}

private fun formatSizeShort(bytes: Long): String {
    if (bytes >= 1024 * 1024) return String.format("%.1f MB", bytes / (1024.0 * 1024.0))
    if (bytes >= 1024) return String.format("%.1f KB", bytes / 1024.0)
    return "$bytes B"
}

private fun cycleItemAction(status: String, current: String): String = when (status) {
    "OnlyLeft" -> when (current) {
        "CopyLeftToRight" -> "DeleteLeft"
        "DeleteLeft" -> "Skip"
        else -> "CopyLeftToRight"
    }
    "OnlyRight" -> when (current) {
        "CopyRightToLeft" -> "DeleteRight"
        "DeleteRight" -> "Skip"
        else -> "CopyRightToLeft"
    }
    "Different", "Conflict" -> when (current) {
        "CopyLeftToRight" -> "CopyRightToLeft"
        "CopyRightToLeft" -> "KeepBoth"
        "KeepBoth" -> "Skip"
        else -> "CopyLeftToRight"
    }
    "Moved" -> when (current) {
        "MoveRight" -> "CopyLeftToRight"
        "CopyLeftToRight" -> "Skip"
        else -> "MoveRight"
    }
    else -> if (current == "Skip") "CopyLeftToRight" else "Skip"
}

private fun defaultItemAction(item: ComparisonItemDto, preset: String): String = when (preset) {
    "mirror_right" -> when (item.status) {
        "OnlyLeft", "Different" -> "CopyLeftToRight"
        "OnlyRight" -> "DeleteRight"
        "Moved" -> "MoveRight"
        else -> "Skip"
    }
    "mirror_left" -> when (item.status) {
        "OnlyRight", "Different" -> "CopyRightToLeft"
        "OnlyLeft" -> "DeleteLeft"
        else -> "Skip"
    }
    else -> when (item.status) {
        "OnlyLeft" -> "CopyLeftToRight"
        "OnlyRight" -> "CopyRightToLeft"
        "Different" -> {
            val lm = item.left?.mtime ?: 0L
            val rm = item.right?.mtime ?: 0L
            if (lm >= rm) "CopyLeftToRight" else "CopyRightToLeft"
        }
        "Moved" -> "MoveRight"
        else -> "Skip"
    }
}

private fun presetActionFor(status: String, preset: String): String = when (preset) {
    "mirror_right" -> when (status) {
        "OnlyLeft", "Different" -> "CopyLeftToRight"
        "OnlyRight" -> "DeleteRight"
        "Moved" -> "MoveRight"
        else -> "Skip"
    }
    "mirror_left" -> when (status) {
        "OnlyRight", "Different" -> "CopyRightToLeft"
        "OnlyLeft" -> "DeleteLeft"
        else -> "Skip"
    }
    else -> when (status) {
        "OnlyLeft" -> "CopyLeftToRight"
        "OnlyRight" -> "CopyRightToLeft"
        "Moved" -> "MoveRight"
        else -> "Skip"
    }
}

private fun itemMatchesCategory(item: ComparisonItemDto, cat: String): Boolean = when (cat) {
    "OnlyLeft" -> item.status == "OnlyLeft"
    "OnlyRight" -> item.status == "OnlyRight"
    "NewerLeft" -> item.status == "Different" && (item.left?.mtime ?: 0L) >= (item.right?.mtime ?: 0L)
    "NewerRight" -> item.status == "Different" && (item.right?.mtime ?: 0L) > (item.left?.mtime ?: 0L)
    "Moved" -> item.status == "Moved"
    "Conflicts" -> item.status == "Conflict"
    "Deletes" -> item.action == "DeleteLeft" || item.action == "DeleteRight"
    else -> false
}

private fun matchesSmartSearch(item: ComparisonItemDto, search: String): Boolean {
    val trimmed = search.trim()
    if (trimmed.isEmpty()) return true
    val low = item.relPath.lowercase()
    val leg = item.legacyRightPath?.lowercase().orEmpty()
    for (tok in trimmed.split(Regex("\\s+"))) {
        val neg = tok.startsWith("!") || tok.startsWith("-")
        val pat = (if (neg) tok.drop(1) else tok).lowercase()
        if (pat.isEmpty()) continue
        val hit = low.contains(pat) || leg.contains(pat)
        if (neg && hit) return false
        if (!neg && !hit) return false
    }
    return true
}

private fun toggleEnabledWithMemory(
    item: ComparisonItemDto,
    enabled: Boolean,
    savedActions: MutableMap<String, String>,
    preset: String
): ComparisonItemDto {
    return if (enabled) {
        val restored = savedActions.remove(item.relPath)?.takeIf { it != "Skip" }
            ?: defaultItemAction(item, preset).takeIf { it != "Skip" }
            ?: when (item.status) {
                "Conflict" -> "KeepBoth"
                "Moved" -> "MoveRight"
                "OnlyRight" -> "CopyRightToLeft"
                else -> "CopyLeftToRight"
            }
        updateItemAction(item, restored)
    } else if (item.action != "Skip") {
        savedActions[item.relPath] = item.action
        updateItemAction(item, "Skip")
    } else {
        item
    }
}

private fun applyBatchOpAndroid(
    item: ComparisonItemDto,
    op: String,
    savedActions: MutableMap<String, String>,
    preset: String
): ComparisonItemDto = when (op) {
    "CopyLeftToRight" -> if (item.left != null) { savedActions.remove(item.relPath); updateItemAction(item, "CopyLeftToRight") } else item
    "CopyRightToLeft" -> if (item.right != null) { savedActions.remove(item.relPath); updateItemAction(item, "CopyRightToLeft") } else item
    "MoveRight" -> if (!item.legacyRightPath.isNullOrBlank()) { savedActions.remove(item.relPath); updateItemAction(item, "MoveRight") }
    else if (item.left != null) { savedActions.remove(item.relPath); updateItemAction(item, "CopyLeftToRight") } else item
    "KeepBoth" -> if (item.left != null && item.right != null) { savedActions.remove(item.relPath); updateItemAction(item, "KeepBoth") } else item
    "DeleteRight" -> if (item.right != null) { savedActions.remove(item.relPath); updateItemAction(item, "DeleteRight") } else item
    "DeleteLeft" -> if (item.left != null) { savedActions.remove(item.relPath); updateItemAction(item, "DeleteLeft") } else item
    "Skip" -> toggleEnabledWithMemory(item, false, savedActions, preset)
    "Preset" -> { savedActions.remove(item.relPath); updateItemAction(item, defaultItemAction(item, preset)) }
    else -> item
}

private fun updateItemAction(item: ComparisonItemDto, newAction: String): ComparisonItemDto {
    val updatedJson = runCatching {
        JSONObject(item.rawJson).apply { put("action", newAction) }.toString()
    }.getOrDefault(item.rawJson)
    return item.copy(action = newAction, rawJson = updatedJson)
}

private fun statusColor(status: String, action: String): Color {
    if (action == "Skip" && status != "Identical" && status != "Conflict") return TextMuted
    return when (status) {
        "Identical" -> StatusGreen
        "OnlyLeft" -> StatusBlue
        "OnlyRight", "Different" -> StatusAmber
        "Conflict" -> StatusRed
        "Moved" -> AccentTeal
        else -> TextMuted
    }
}

private fun actionBadgeLabel(status: String, action: String, lang: String): String = when {
    action == "MoveRight" -> "=> ${tr(lang, "Перенести", "Move")}"
    action == "CopyLeftToRight" -> "-> ${tr(lang, "Вправо", "Right")}"
    action == "CopyRightToLeft" -> "<- ${tr(lang, "Влево", "Left")}"
    action == "DeleteLeft" -> "X ${tr(lang, "Удал. Л", "Del L")}"
    action == "DeleteRight" -> "X ${tr(lang, "Удал. П", "Del R")}"
    action == "KeepBoth" -> "!= ${tr(lang, "Оба", "Both")}"
    status == "Identical" -> "= ${tr(lang, "Равны", "Equal")}"
    status == "Conflict" -> "! ${tr(lang, "Конфл.", "Conflict")}"
    else -> "— ${tr(lang, "Пропуск", "Skip")}"
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun AllFilesAccessPrompt(lang: String, onGrantedChanged: () -> Unit = {}) {
    val context = LocalContext.current
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && !Environment.isExternalStorageManager()) {
        OutlinedButton(
            onClick = {
                val intent = Intent(
                    Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                    Uri.parse("package:${context.packageName}")
                )
                runCatching { context.startActivity(intent) }
                onGrantedChanged()
            },
            border = BorderStroke(1.dp, StatusAmber),
            modifier = Modifier.fillMaxWidth()
        ) {
            Text(
                tr(
                    lang,
                    "Разрешить доступ ко всем папкам (для любых папок без копий)",
                    "Grant All-Files access (direct access to any folder)"
                ),
                color = StatusAmber,
                style = MaterialTheme.typography.labelMedium
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun BuiltInFtpServerCard(lang: String) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var status by remember { mutableStateOf(FtpServerStatusDto(running = false)) }
    var rootDir by remember { mutableStateOf(defaultStoragePath(context)) }
    var ftpSafUri by remember { mutableStateOf<String?>(null) }
    var ftpBusy by remember { mutableStateOf(false) }
    var portInput by remember { mutableStateOf("2121") }
    var userInput by remember { mutableStateOf("") }
    var passInput by remember { mutableStateOf("") }
    var readOnly by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        status = withContext(Dispatchers.IO) {
            LierSyncNative.parseFtpStatus(LierSyncNative.getFtpServerStatusJson())
        }
        if (status.rootDir.isNotBlank()) rootDir = status.rootDir
    }

    val folderPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }
            ftpBusy = true
            scope.launch(Dispatchers.IO) {
                val (resolved, safStr) = LierSyncService.resolvePickedFolder(context, uri, "ftp_root")
                withContext(Dispatchers.Main) {
                    rootDir = resolved
                    ftpSafUri = safStr
                    ftpBusy = false
                }
            }
        }
    }

    LierCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    tr(lang, "Встроенный FTP-сервер", "Built-in FTP Server"),
                    fontWeight = FontWeight.SemiBold,
                    color = TextMain
                )
                Text(
                    if (status.running) tr(lang, "Активен для ПК и др. устройств", "Active for PC & LAN devices")
                    else tr(lang, "Запустите, чтобы открыть папки телефона по FTP", "Start to share phone folders over FTP"),
                    style = MaterialTheme.typography.labelSmall,
                    color = if (status.running) AccentTeal else TextMuted
                )
            }
            Button(
                enabled = !ftpBusy,
                onClick = {
                    ftpBusy = true
                    scope.launch(Dispatchers.IO) {
                        if (status.running) {
                            LierSyncNative.stopFtpServer()
                            ftpSafUri?.let { uriStr ->
                                LierSyncService.mirrorLocalToSaf(context, File(rootDir), Uri.parse(uriStr))
                            }
                            withContext(Dispatchers.Main) {
                                status = FtpServerStatusDto(running = false)
                                ftpBusy = false
                            }
                            LierSyncState.addLog(tr(lang, "FTP-сервер остановлен", "FTP server stopped"))
                        } else {
                            ftpSafUri?.let { uriStr ->
                                LierSyncService.mirrorSafToLocal(context, Uri.parse(uriStr), File(rootDir))
                            }
                            val p = portInput.trim().toIntOrNull() ?: 2121
                            val raw = LierSyncNative.startFtpServerJson(
                                rootDir.trim(),
                                p,
                                userInput.trim(),
                                passInput,
                                readOnly
                            )
                            val parsed = LierSyncNative.parseFtpStatus(raw)
                            withContext(Dispatchers.Main) {
                                status = parsed
                                ftpBusy = false
                            }
                            if (parsed.running) {
                                LierSyncState.addLog("${tr(lang, "FTP-сервер запущен", "FTP server started")}: ${parsed.urls.firstOrNull().orEmpty()}")
                            } else {
                                LierSyncState.addLog("${tr(lang, "Ошибка FTP-сервера", "FTP server error")}: ${parsed.error.orEmpty()}")
                            }
                        }
                    }
                },
                colors = ButtonDefaults.buttonColors(
                    containerColor = if (status.running) AccentRed else AccentTeal,
                    contentColor = if (status.running) TextMain else BgBase
                )
            ) {
                Text(
                    if (status.running) tr(lang, "Остановить", "Stop")
                    else tr(lang, "Запустить", "Start"),
                    fontWeight = FontWeight.SemiBold
                )
            }
        }

        if (ftpBusy) {
            LinearProgressIndicator(
                modifier = Modifier.fillMaxWidth().height(3.dp),
                color = AccentTeal,
                trackColor = BgElevated
            )
        }

        if (!status.running) {
            AllFilesAccessPrompt(lang = lang)

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                OutlinedTextField(
                    value = rootDir,
                    onValueChange = {
                        rootDir = it
                        ftpSafUri = null
                    },
                    label = {
                        Text(
                            if (ftpSafUri != null) tr(lang, "Корневая папка (Files/SAF)", "Root folder (Files/SAF)")
                            else tr(lang, "Корневая папка", "Root folder")
                        )
                    },
                    singleLine = true,
                    modifier = Modifier.weight(1f)
                )
                OutlinedButton(
                    onClick = { folderPicker.launch(null) },
                    border = TealBorder
                ) {
                    Icon(LierIcons.Folder, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(16.dp))
                }
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                OutlinedTextField(
                    value = portInput,
                    onValueChange = { portInput = it.filter { c -> c.isDigit() }.take(5) },
                    label = { Text(tr(lang, "Порт", "Port")) },
                    singleLine = true,
                    modifier = Modifier.width(86.dp)
                )
                OutlinedTextField(
                    value = userInput,
                    onValueChange = { userInput = it },
                    label = { Text(tr(lang, "Логин (опц.)", "User (opt)")) },
                    singleLine = true,
                    modifier = Modifier.weight(1f)
                )
                OutlinedTextField(
                    value = passInput,
                    onValueChange = { passInput = it },
                    label = { Text(tr(lang, "Пароль", "Pass")) },
                    visualTransformation = PasswordVisualTransformation(),
                    singleLine = true,
                    modifier = Modifier.weight(1f)
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    tr(lang, "Только чтение (защита от записи)", "Read-only mode"),
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted
                )
                Switch(
                    checked = readOnly,
                    onCheckedChange = { readOnly = it },
                    colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                )
            }
        } else {
            status.urls.forEach { url ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(url, color = AccentTeal, fontWeight = FontWeight.SemiBold)
                    IconButton(onClick = { copyToPhoneClipboard(context, url, "LierSync FTP URL") }) {
                        Icon(LierIcons.Copy, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(16.dp))
                    }
                }
            }
            Text(
                "${tr(lang, "Папка", "Folder")}: ${status.rootDir}",
                style = MaterialTheme.typography.labelSmall,
                color = TextMuted
            )
            if (ftpSafUri != null) {
                OutlinedButton(
                    enabled = !ftpBusy,
                    onClick = {
                        ftpBusy = true
                        scope.launch(Dispatchers.IO) {
                            ftpSafUri?.let { u ->
                                LierSyncService.mirrorSafToLocal(context, Uri.parse(u), File(rootDir))
                                LierSyncService.mirrorLocalToSaf(context, File(rootDir), Uri.parse(u))
                            }
                            withContext(Dispatchers.Main) { ftpBusy = false }
                        }
                    },
                    border = TealBorder,
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text(tr(lang, "Обновить папку из Files (SAF)", "Refresh Files (SAF) mirror"), color = AccentTeal)
                }
            }
        }

        status.error?.takeIf { it.isNotBlank() }?.let { err ->
            Text(err, style = MaterialTheme.typography.labelSmall, color = StatusRed)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun OneTimeFolderSyncScreen() {
    val context = LocalContext.current
    val lang by LierSyncState.language.collectAsState()
    val targetAddr by LierSyncState.targetAddr.collectAsState()
    val scope = rememberCoroutineScope()

    var leftDir by remember { mutableStateOf(defaultStoragePath(context, "LierSync")) }
    var leftSafUri by remember { mutableStateOf<String?>(null) }

    var targetMode by remember { mutableStateOf("peer") } // "local" | "peer" | "ftp"
    var rightLocalDir by remember { mutableStateOf("") }
    var rightSafUri by remember { mutableStateOf<String?>(null) }

    var peerAddrInput by remember { mutableStateOf(targetAddr) }
    var peerRemoteDir by remember { mutableStateOf("default") }

    var ftpHost by remember { mutableStateOf("192.168.1.100") }
    var ftpPort by remember { mutableStateOf("2121") }
    var ftpUser by remember { mutableStateOf("") }
    var ftpPass by remember { mutableStateOf("") }
    var ftpPath by remember { mutableStateOf("/") }

    var computeHash by remember { mutableStateOf(false) }
    var activePreset by remember { mutableStateOf("two_way") }
    var activeFilter by remember { mutableStateOf("all") }
    var dirFilter by remember { mutableStateOf("") }
    var extFilter by remember { mutableStateOf("") }
    var searchQuery by remember { mutableStateOf("") }

    var items by remember { mutableStateOf<List<ComparisonItemDto>>(emptyList()) }
    val savedActions = remember { mutableMapOf<String, String>() }
    var selectedPaths by remember { mutableStateOf<Set<String>>(emptySet()) }
    var hasCompared by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var statusText by remember { mutableStateOf("") }
    var showConflictDialog by remember { mutableStateOf(false) }
    var showDeleteConfirm by remember { mutableStateOf(false) }

    LaunchedEffect(targetAddr) {
        if (peerAddrInput.isBlank() || peerAddrInput == "192.168.43.1:47789") {
            peerAddrInput = targetAddr
        }
    }

    val pickLeftLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }
            busy = true
            statusText = tr(lang, "Подготовка выбранной папки...", "Preparing picked folder...")
            scope.launch(Dispatchers.IO) {
                val (resolved, safStr) = LierSyncService.resolvePickedFolder(context, uri, "once_left")
                val count = File(resolved).walkTopDown().count { it.isFile }
                withContext(Dispatchers.Main) {
                    leftDir = resolved
                    leftSafUri = safStr
                    busy = false
                    statusText = "${tr(lang, "Готово файлов", "Files ready")}: $count"
                }
            }
        }
    }

    val pickRightLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }
            busy = true
            statusText = tr(lang, "Подготовка правой папки...", "Preparing right folder...")
            scope.launch(Dispatchers.IO) {
                val (resolved, safStr) = LierSyncService.resolvePickedFolder(context, uri, "once_right")
                val count = File(resolved).walkTopDown().count { it.isFile }
                withContext(Dispatchers.Main) {
                    rightLocalDir = resolved
                    rightSafUri = safStr
                    busy = false
                    statusText = "${tr(lang, "Файлов справа", "Right files ready")}: $count"
                }
            }
        }
    }

    val remoteActivity by LierSyncState.remoteActivity.collectAsState()
    var syncProgress by remember { mutableStateOf(FolderSyncProgressDto()) }
    var savedCheckpoint by remember { mutableStateOf(SavedSyncCheckpointDto()) }

    LaunchedEffect(Unit) {
        savedCheckpoint = withContext(Dispatchers.IO) {
            LierSyncNative.parseSavedCheckpoint(LierSyncNative.getSavedSyncCheckpointJson())
        }
    }

    LaunchedEffect(busy) {
        if (!busy) {
            syncProgress = FolderSyncProgressDto()
            return@LaunchedEffect
        }
        while (busy) {
            syncProgress = withContext(Dispatchers.IO) {
                LierSyncNative.parseFolderSyncProgress(LierSyncNative.getFolderSyncProgressJson())
            }
            delay(200L)
        }
    }

    fun buildTargets(): Pair<String, String> {
        val ftpJson = JSONObject()
            .put("host", ftpHost.trim())
            .put("port", ftpPort.trim().toIntOrNull() ?: 2121)
            .put("username", ftpUser.trim())
            .put("password", ftpPass)
            .put("remote_dir", ftpPath.trim().ifEmpty { "/" })
            .toString()

        val rightTarget = when (targetMode) {
            "local" -> rightLocalDir.trim()
            "ftp" -> ""
            else -> JSONObject()
                .put("addr", peerAddrInput.trim())
                .put("remote_dir", peerRemoteDir.trim().ifEmpty { "default" })
                .toString()
        }
        return rightTarget to ftpJson
    }

    fun runCompare() {
        if (busy) return
        busy = true
        statusText = tr(lang, "Сканирование и сравнение...", "Scanning and comparing...")
        val (rightTarget, ftpJson) = buildTargets()
        val lSaf = leftSafUri
        val rSaf = rightSafUri
        val lPath = leftDir.trim()
        val rPath = rightLocalDir.trim()
        scope.launch(Dispatchers.IO) {
            lSaf?.let { u ->
                LierSyncService.mirrorSafToLocal(context, Uri.parse(u), File(lPath))
            }
            if (targetMode == "local" && rSaf != null) {
                LierSyncService.mirrorSafToLocal(context, Uri.parse(rSaf), File(rPath))
            }
            val raw = LierSyncNative.compareFoldersOnceJson(
                targetMode,
                lPath,
                rightTarget,
                ftpJson,
                computeHash,
                activePreset
            )
            val parsed = LierSyncNative.parseFolderCompareResult(raw)
            withContext(Dispatchers.Main) {
                busy = false
                if (parsed.ok) {
                    hasCompared = true
                    items = parsed.items
                    savedActions.clear()
                    selectedPaths = emptySet()
                    val act = parsed.items.count { it.action != "Skip" }
                    statusText = "${tr(lang, "Найдено", "Found")}: ${parsed.items.size} · ${tr(lang, "действий", "actions")}: $act"
                } else {
                    statusText = "${tr(lang, "Ошибка", "Error")}: ${parsed.error.orEmpty()}"
                }
            }
        }
    }

    fun runExecute() {
        if (busy || items.isEmpty()) return
        busy = true
        statusText = tr(lang, "Синхронизация файлов...", "Syncing files...")
        val (rightTarget, ftpJson) = buildTargets()
        val lSaf = leftSafUri
        val rSaf = rightSafUri
        val lPath = leftDir.trim()
        val rPath = rightLocalDir.trim()
        val arr = JSONArray().apply {
            items.forEach { put(JSONObject(it.rawJson)) }
        }
        scope.launch(Dispatchers.IO) {
            val raw = LierSyncNative.executeFolderSyncOnceJson(
                targetMode,
                lPath,
                rightTarget,
                ftpJson,
                arr.toString()
            )
            val obj = runCatching { JSONObject(raw) }.getOrNull()
            if (obj?.optBoolean("ok") == true) {
                lSaf?.let { u ->
                    LierSyncService.mirrorLocalToSaf(context, File(lPath), Uri.parse(u))
                }
                if (targetMode == "local" && rSaf != null) {
                    LierSyncService.mirrorLocalToSaf(context, File(rPath), Uri.parse(rSaf))
                }
            }
            withContext(Dispatchers.Main) {
                busy = false
                if (obj?.optBoolean("ok") == true) {
                    val push = obj.optInt("copied_left_to_right")
                    val pull = obj.optInt("copied_right_to_left")
                    val moved = obj.optInt("moved_right")
                    val del = obj.optInt("deleted_left") + obj.optInt("deleted_right")
                    statusText = "${tr(lang, "Готово", "Done")}: -> $push | <- $pull | => $moved | ${tr(lang, "удал.", "del")} $del"
                    runCompare()
                } else {
                    statusText = "${tr(lang, "Ошибка", "Error")}: ${obj?.optString("error") ?: raw}"
                }
                savedCheckpoint = withContext(Dispatchers.IO) {
                    LierSyncNative.parseSavedCheckpoint(LierSyncNative.getSavedSyncCheckpointJson())
                }
            }
        }
    }

    fun runResumeSaved() {
        if (busy) return
        busy = true
        statusText = tr(lang, "Возобновление прерванной синхронизации...", "Resuming interrupted sync...")
        val lSaf = leftSafUri
        val rSaf = rightSafUri
        val lPath = leftDir.trim()
        val rPath = rightLocalDir.trim()
        scope.launch(Dispatchers.IO) {
            val raw = LierSyncNative.resumeSavedFolderSyncJson()
            val obj = runCatching { JSONObject(raw) }.getOrNull()
            if (obj?.optBoolean("ok") == true) {
                lSaf?.let { u ->
                    LierSyncService.mirrorLocalToSaf(context, File(lPath), Uri.parse(u))
                }
                if (targetMode == "local" && rSaf != null) {
                    LierSyncService.mirrorLocalToSaf(context, File(rPath), Uri.parse(rSaf))
                }
            }
            val cpNext = LierSyncNative.parseSavedCheckpoint(LierSyncNative.getSavedSyncCheckpointJson())
            withContext(Dispatchers.Main) {
                busy = false
                savedCheckpoint = cpNext
                if (obj?.optBoolean("ok") == true) {
                    val push = obj.optInt("copied_left_to_right")
                    val pull = obj.optInt("copied_right_to_left")
                    val moved = obj.optInt("moved_right")
                    val del = obj.optInt("deleted_left") + obj.optInt("deleted_right")
                    statusText = "${tr(lang, "Готово", "Done")}: -> $push | <- $pull | => $moved | ${tr(lang, "удал.", "del")} $del"
                } else {
                    statusText = "${tr(lang, "Ошибка", "Error")}: ${obj?.optString("error") ?: raw}"
                }
            }
        }
    }

    val conflictItems = remember(items) { items.filter { it.status == "Conflict" } }
    val pendingDeletes = remember(items) { items.count { it.action == "DeleteLeft" || it.action == "DeleteRight" } }
    val actionableCount = remember(items) { items.count { it.action != "Skip" } }
    val identicalCount = remember(items) { items.count { it.status == "Identical" } }
    val movedCount = remember(items) { items.count { it.status == "Moved" } }
    val diffCount = remember(items) { items.count { it.status == "OnlyLeft" || it.status == "OnlyRight" || it.status == "Different" } }

    val dirOptions = remember(items) {
        items.mapTo(sortedSetOf()) { item ->
            val slash = item.relPath.indexOf('/')
            if (slash > 0) item.relPath.substring(0, slash + 1) else "(root)"
        }.toList()
    }
    val extOptions = remember(items) {
        items.mapNotNullTo(sortedSetOf()) { item ->
            val name = item.relPath.substringAfterLast('/')
            val dot = name.lastIndexOf('.')
            if (dot > 0 && name.length - dot <= 10) "." + name.substring(dot + 1).lowercase() else null
        }.toList()
    }

    val filteredItems = remember(items, activeFilter, dirFilter, extFilter, searchQuery) {
        items.filter { item ->
            val okFilter = when (activeFilter) {
                "actionable" -> item.action != "Skip"
                "push" -> item.action == "CopyLeftToRight" || item.action == "MoveRight"
                "pull" -> item.action == "CopyRightToLeft"
                "only_left" -> item.status == "OnlyLeft"
                "only_right" -> item.status == "OnlyRight"
                "newer_left" -> itemMatchesCategory(item, "NewerLeft")
                "newer_right" -> itemMatchesCategory(item, "NewerRight")
                "moved" -> item.status == "Moved"
                "conflicts" -> item.status == "Conflict"
                "deletes" -> item.action == "DeleteLeft" || item.action == "DeleteRight"
                "skipped" -> item.action == "Skip" && item.status != "Identical"
                "identical" -> item.status == "Identical"
                else -> true
            }
            val okDir = when {
                dirFilter.isEmpty() -> true
                dirFilter == "(root)" -> !item.relPath.contains('/')
                else -> item.relPath.startsWith(dirFilter)
            }
            val okExt = if (extFilter.isEmpty()) true else {
                val name = item.relPath.substringAfterLast('/')
                name.lowercase().endsWith(extFilter)
            }
            okFilter && okDir && okExt && matchesSmartSearch(item, searchQuery)
        }
    }

    if (showConflictDialog) {
        AlertDialog(
            onDismissRequest = { showConflictDialog = false },
            containerColor = BgSurface,
            title = { Text(tr(lang, "Конфликты", "Resolve Conflicts"), color = TextMain) },
            text = {
                Column(
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedButton(
                            onClick = { items = items.map { if (it.status == "Conflict") updateItemAction(it, "CopyLeftToRight") else it } },
                            border = TealBorder
                        ) { Text(tr(lang, "Все левые", "All Left"), color = AccentTeal) }
                        OutlinedButton(
                            onClick = { items = items.map { if (it.status == "Conflict") updateItemAction(it, "CopyRightToLeft") else it } },
                            border = TealBorder
                        ) { Text(tr(lang, "Все правые", "All Right"), color = AccentTeal) }
                        OutlinedButton(
                            onClick = { items = items.map { if (it.status == "Conflict") updateItemAction(it, "KeepBoth") else it } },
                            border = TealBorder
                        ) { Text(tr(lang, "Оба (.conflict)", "Keep Both"), color = AccentTeal) }
                    }
                    conflictItems.forEach { ci ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(8.dp))
                                .background(BgElevated)
                                .padding(8.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(ci.relPath, color = TextMain, style = MaterialTheme.typography.bodySmall)
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                listOf(
                                    "CopyLeftToRight" to tr(lang, "Левый", "Left"),
                                    "CopyRightToLeft" to tr(lang, "Правый", "Right"),
                                    "KeepBoth" to tr(lang, "Оба", "Both"),
                                    "Skip" to tr(lang, "Пропуск", "Skip")
                                ).forEach { (act, lbl) ->
                                    FilterChip(
                                        selected = ci.action == act,
                                        onClick = {
                                            items = items.map { if (it.relPath == ci.relPath) updateItemAction(it, act) else it }
                                        },
                                        label = { Text(lbl) },
                                        colors = FilterChipDefaults.filterChipColors(
                                            selectedContainerColor = AccentTeal,
                                            selectedLabelColor = BgBase
                                        )
                                    )
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { showConflictDialog = false }) {
                    Text(tr(lang, "Готово", "Done"), color = AccentTeal)
                }
            }
        )
    }

    if (showDeleteConfirm) {
        AlertDialog(
            onDismissRequest = { showDeleteConfirm = false },
            containerColor = BgSurface,
            title = { Text(tr(lang, "Удаление файлов", "Confirm Deletions"), color = StatusRed) },
            text = {
                Text(
                    "${tr(lang, "Будет безвозвратно удалено файлов:", "Files to be permanently deleted:")} $pendingDeletes",
                    color = TextMain
                )
            },
            dismissButton = {
                TextButton(onClick = { showDeleteConfirm = false }) {
                    Text(tr(lang, "Отмена", "Cancel"), color = TextMuted)
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        showDeleteConfirm = false
                        runExecute()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = AccentRed, contentColor = TextMain)
                ) {
                    Text(tr(lang, "Удалить и синхр.", "Delete & Sync"))
                }
            }
        )
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 18.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item(key = "once_config", contentType = "once_config") {
            LierCard {
                Text(
                    tr(lang, "Разовая синхронизация папок", "One-Time Folder Sync"),
                    fontWeight = FontWeight.SemiBold,
                    color = TextMain
                )

                AllFilesAccessPrompt(lang = lang)

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = leftDir,
                        onValueChange = {
                            leftDir = it
                            leftSafUri = null
                        },
                        label = {
                            Text(
                                if (leftSafUri != null) tr(lang, "Папка на телефоне (Files/SAF)", "Phone folder (Files/SAF)")
                                else tr(lang, "Папка на телефоне (Левая)", "Phone folder (Left)")
                            )
                        },
                        singleLine = true,
                        modifier = Modifier.weight(1f)
                    )
                    OutlinedButton(
                        enabled = !busy,
                        onClick = { pickLeftLauncher.launch(null) },
                        border = TealBorder
                    ) {
                        Icon(LierIcons.Folder, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(16.dp))
                    }
                }

                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        "peer" to tr(lang, "Пир (P2P)", "Peer (P2P)"),
                        "ftp" to "FTP",
                        "local" to tr(lang, "Локальная", "Local")
                    ).forEach { (m, label) ->
                        FilterChip(
                            selected = targetMode == m,
                            onClick = {
                                targetMode = m
                                items = emptyList()
                                hasCompared = false
                            },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }

                when (targetMode) {
                    "local" -> Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        OutlinedTextField(
                            value = rightLocalDir,
                            onValueChange = {
                                rightLocalDir = it
                                rightSafUri = null
                            },
                            label = {
                                Text(
                                    if (rightSafUri != null) tr(lang, "Вторая папка (Files/SAF)", "Target folder (Files/SAF)")
                                    else tr(lang, "Вторая папка (Правая)", "Target local folder (Right)")
                                )
                            },
                            singleLine = true,
                            modifier = Modifier.weight(1f)
                        )
                        OutlinedButton(
                            enabled = !busy,
                            onClick = { pickRightLauncher.launch(null) },
                            border = TealBorder
                        ) {
                            Icon(LierIcons.Folder, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(16.dp))
                        }
                    }
                    "ftp" -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedTextField(
                                value = ftpHost,
                                onValueChange = { ftpHost = it },
                                label = { Text("FTP IP / Host") },
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                            OutlinedTextField(
                                value = ftpPort,
                                onValueChange = { ftpPort = it.filter { c -> c.isDigit() }.take(5) },
                                label = { Text(tr(lang, "Порт", "Port")) },
                                singleLine = true,
                                modifier = Modifier.width(86.dp)
                            )
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            OutlinedTextField(
                                value = ftpUser,
                                onValueChange = { ftpUser = it },
                                label = { Text(tr(lang, "Логин", "User")) },
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                            OutlinedTextField(
                                value = ftpPass,
                                onValueChange = { ftpPass = it },
                                label = { Text(tr(lang, "Пароль", "Pass")) },
                                visualTransformation = PasswordVisualTransformation(),
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                        }
                        OutlinedTextField(
                            value = ftpPath,
                            onValueChange = { ftpPath = it },
                            label = { Text(tr(lang, "Путь на FTP (/Download)", "FTP Path (/)")) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                    else -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        OutlinedTextField(
                            value = peerAddrInput,
                            onValueChange = { peerAddrInput = it },
                            label = { Text(tr(lang, "Адрес ПК/пира (ip:47789)", "Peer address (ip:47789)")) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                        OutlinedTextField(
                            value = peerRemoteDir,
                            onValueChange = { peerRemoteDir = it },
                            label = { Text(tr(lang, "ID общей папки или путь на ПК", "Shared folder ID or PC path")) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        tr(lang, "Точное сравнение (SHA-256)", "Exact compare (SHA-256)"),
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted
                    )
                    Switch(
                        checked = computeHash,
                        onCheckedChange = { computeHash = it },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }

                Button(
                    onClick = { runCompare() },
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth(),
                    colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                ) {
                    Text(
                        if (busy) tr(lang, "Выполнение...", "Working...")
                        else tr(lang, "Сравнить папки", "Compare Folders"),
                        fontWeight = FontWeight.SemiBold
                    )
                }

                if (busy) {
                    val ratio = when {
                        syncProgress.totalBytes > 0L -> (syncProgress.bytesDone.toFloat() / syncProgress.totalBytes.toFloat()).coerceIn(0f, 1f)
                        syncProgress.totalItems > 0 -> (syncProgress.doneItems.toFloat() / syncProgress.totalItems.toFloat()).coerceIn(0f, 1f)
                        else -> null
                    }
                    if (ratio != null && syncProgress.running) {
                        LinearProgressIndicator(
                            progress = { ratio },
                            modifier = Modifier.fillMaxWidth().height(5.dp),
                            color = if (syncProgress.paused) StatusAmber else AccentTeal,
                            trackColor = BgElevated
                        )
                        val spd = if (syncProgress.speedBps > 0L) " · ${formatSizeShort(syncProgress.speedBps)}/s" else ""
                        val stPrefix = when {
                            syncProgress.paused -> "[${tr(lang, "ПАУЗА", "PAUSED")}] "
                            syncProgress.waitingNetwork -> "[${tr(lang, "Ожидание сети", "Waiting Wi-Fi")}] "
                            else -> ""
                        }
                        Text(
                            "$stPrefix${syncProgress.doneItems}/${syncProgress.totalItems} (${formatSizeShort(syncProgress.bytesDone)}/${formatSizeShort(syncProgress.totalBytes)}$spd) ${syncProgress.currentPath}",
                            style = MaterialTheme.typography.labelSmall,
                            color = if (syncProgress.paused || syncProgress.waitingNetwork) StatusAmber else AccentTeal
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            OutlinedButton(
                                onClick = {
                                    scope.launch(Dispatchers.IO) {
                                        if (syncProgress.paused) LierSyncNative.resumeFolderSync()
                                        else LierSyncNative.pauseFolderSync()
                                    }
                                },
                                modifier = Modifier.weight(1f)
                            ) {
                                Text(
                                    if (syncProgress.paused) tr(lang, "Продолжить", "Resume")
                                    else tr(lang, "Пауза", "Pause"),
                                    color = AccentTeal
                                )
                            }
                            OutlinedButton(
                                onClick = {
                                    scope.launch(Dispatchers.IO) { LierSyncNative.cancelFolderSync() }
                                },
                                border = BorderStroke(1.dp, StatusRed),
                                modifier = Modifier.weight(1f)
                            ) {
                                Text(tr(lang, "Отмена", "Cancel"), color = StatusRed)
                            }
                        }
                    } else {
                        LinearProgressIndicator(
                            modifier = Modifier.fillMaxWidth().height(4.dp),
                            color = AccentTeal,
                            trackColor = BgElevated
                        )
                    }
                }
                if (!busy && savedCheckpoint.hasSaved && savedCheckpoint.remaining > 0) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(BgElevated)
                            .border(1.dp, AccentTeal, RoundedCornerShape(8.dp))
                            .padding(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                "${tr(lang, "Прерванная синхронизация", "Interrupted sync")}: ${savedCheckpoint.remaining} ${tr(lang, "ф.", "files")}",
                                style = MaterialTheme.typography.labelMedium,
                                color = AccentTeal,
                                fontWeight = FontWeight.SemiBold
                            )
                            Text(
                                savedCheckpoint.leftDir,
                                style = MaterialTheme.typography.labelSmall,
                                color = TextMuted
                            )
                        }
                        Button(
                            onClick = { runResumeSaved() },
                            colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                        ) {
                            Text(tr(lang, "Продолжить", "Resume"))
                        }
                        TextButton(
                            onClick = {
                                scope.launch(Dispatchers.IO) {
                                    LierSyncNative.discardSavedSyncCheckpoint()
                                    val updated = LierSyncNative.parseSavedCheckpoint(LierSyncNative.getSavedSyncCheckpointJson())
                                    withContext(Dispatchers.Main) { savedCheckpoint = updated }
                                }
                            }
                        ) {
                            Text(tr(lang, "Сбросить", "Reset"), color = StatusRed)
                        }
                    }
                }
                remoteActivity?.let { banner ->
                    Text(
                        banner,
                        style = MaterialTheme.typography.labelSmall,
                        color = AccentTeal
                    )
                }
                if (statusText.isNotBlank()) {
                    Text(
                        statusText,
                        style = MaterialTheme.typography.bodySmall,
                        color = if (statusText.startsWith("Ошибка") || statusText.startsWith("Error")) StatusRed else AccentTeal
                    )
                }
            }
        }

        if (targetMode == "ftp") {
            item(key = "once_ftp_server", contentType = "ftp_server_card") {
                BuiltInFtpServerCard(lang = lang)
            }
        }

        if (hasCompared) {
            item(key = "once_controls", contentType = "once_controls") {
                LierCard {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf(
                            "two_way" to tr(lang, "Двусторонняя", "Two-way"),
                            "mirror_right" to tr(lang, "Вправо (Зеркало)", "Mirror L->R"),
                            "mirror_left" to tr(lang, "Влево (Зеркало)", "Mirror R<-L")
                        ).forEach { (pKey, lbl) ->
                            FilterChip(
                                selected = activePreset == pKey,
                                onClick = {
                                    activePreset = pKey
                                    savedActions.clear()
                                    items = items.map { updateItemAction(it, defaultItemAction(it, pKey)) }
                                },
                                label = { Text(lbl) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                        }
                    }

                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("${tr(lang, "Равных", "Eq")}: $identicalCount", color = StatusGreen, style = MaterialTheme.typography.labelSmall)
                        Text("${tr(lang, "Перенос", "Moved")}: $movedCount", color = AccentTeal, style = MaterialTheme.typography.labelSmall)
                        Text("${tr(lang, "Разных", "Diff")}: $diffCount", color = StatusAmber, style = MaterialTheme.typography.labelSmall)
                        Text("${tr(lang, "Конфл.", "Confl")}: ${conflictItems.size}", color = StatusRed, style = MaterialTheme.typography.labelSmall)
                        Text("${tr(lang, "Действий", "Act")}: $actionableCount", color = AccentTeal, style = MaterialTheme.typography.labelSmall)
                    }

                    if (conflictItems.isNotEmpty()) {
                        OutlinedButton(
                            onClick = { showConflictDialog = true },
                            border = BorderStroke(1.dp, StatusRed),
                            modifier = Modifier.fillMaxWidth()
                        ) {
                            Text(
                                "${tr(lang, "Разрешить конфликты", "Resolve Conflicts")} (${conflictItems.size})",
                                color = StatusRed
                            )
                        }
                    }

                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf(
                            "all" to tr(lang, "Все", "All"),
                            "actionable" to tr(lang, "К выполнению", "Actionable"),
                            "push" to tr(lang, "-> Вправо", "-> Right"),
                            "pull" to tr(lang, "<- Влево", "<- Left"),
                            "only_left" to tr(lang, "Только слева", "Only L"),
                            "only_right" to tr(lang, "Только справа", "Only R"),
                            "newer_left" to tr(lang, "Новее слева", "Newer L"),
                            "newer_right" to tr(lang, "Новее справа", "Newer R"),
                            "moved" to tr(lang, "=> Перенос", "=> Moved"),
                            "conflicts" to tr(lang, "Конфликты", "Conflicts"),
                            "deletes" to tr(lang, "Удаления", "Deletes"),
                            "skipped" to tr(lang, "Отключены", "Skipped")
                        ).forEach { (fKey, lbl) ->
                            FilterChip(
                                selected = activeFilter == fKey,
                                onClick = { activeFilter = fKey },
                                label = { Text(lbl) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                        }
                    }

                    if (dirOptions.size > 1) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            FilterChip(
                                selected = dirFilter.isEmpty(),
                                onClick = { dirFilter = "" },
                                label = { Text(tr(lang, "Все папки", "All dirs")) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                            dirOptions.take(12).forEach { d ->
                                FilterChip(
                                    selected = dirFilter == d,
                                    onClick = { dirFilter = if (dirFilter == d) "" else d },
                                    label = { Text(d) },
                                    colors = FilterChipDefaults.filterChipColors(
                                        selectedContainerColor = AccentTeal,
                                        selectedLabelColor = BgBase
                                    )
                                )
                            }
                        }
                    }

                    if (extOptions.size > 1) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            FilterChip(
                                selected = extFilter.isEmpty(),
                                onClick = { extFilter = "" },
                                label = { Text(tr(lang, "Все форматы", "All types")) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                            extOptions.take(10).forEach { ex ->
                                FilterChip(
                                    selected = extFilter == ex,
                                    onClick = { extFilter = if (extFilter == ex) "" else ex },
                                    label = { Text(ex) },
                                    colors = FilterChipDefaults.filterChipColors(
                                        selectedContainerColor = AccentTeal,
                                        selectedLabelColor = BgBase
                                    )
                                )
                            }
                        }
                    }

                    OutlinedTextField(
                        value = searchQuery,
                        onValueChange = { searchQuery = it },
                        label = { Text(tr(lang, "Поиск (!слово исключить)...", "Search (!word exclude)...")) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )

                    // Category Quick-Toggle Checkboxes (keeps other filters untouched!)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(BgElevated)
                            .padding(8.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            tr(lang, "Галочки групп (отключить категорию):", "Group toggles:"),
                            style = MaterialTheme.typography.labelSmall,
                            color = TextMuted
                        )
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            listOf(
                                "OnlyLeft" to tr(lang, "Новые слева →", "Only L →"),
                                "OnlyRight" to tr(lang, "Новые справа ←", "Only R ←"),
                                "NewerLeft" to tr(lang, "Новее слева →", "Newer L →"),
                                "NewerRight" to tr(lang, "Новее справа ←", "Newer R ←"),
                                "Moved" to tr(lang, "Перенос =>", "Moved =>"),
                                "Deletes" to tr(lang, "Удаления", "Deletes")
                            ).forEach { (catKey, catLbl) ->
                                val inCat = items.filter { itemMatchesCategory(it, catKey) }
                                if (inCat.isNotEmpty()) {
                                    val actCat = inCat.count { it.action != "Skip" }
                                    val checked = actCat > 0
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        modifier = Modifier.clickable(enabled = !busy) {
                                            val enableNext = !checked
                                            items = items.map {
                                                if (itemMatchesCategory(it, catKey)) {
                                                    toggleEnabledWithMemory(it, enableNext, savedActions, activePreset)
                                                } else it
                                            }
                                        }
                                    ) {
                                        Checkbox(
                                            checked = checked,
                                            enabled = !busy,
                                            onCheckedChange = { enableNext ->
                                                items = items.map {
                                                    if (itemMatchesCategory(it, catKey)) {
                                                        toggleEnabledWithMemory(it, enableNext, savedActions, activePreset)
                                                    } else it
                                                }
                                            },
                                            colors = CheckboxDefaults.colors(checkedColor = AccentTeal, checkmarkColor = BgBase)
                                        )
                                        Text("$catLbl ($actCat/${inCat.size})", style = MaterialTheme.typography.labelSmall, color = TextMain)
                                    }
                                }
                            }
                        }

                        val filteredTotal = filteredItems.size
                        val filteredActive = filteredItems.count { it.action != "Skip" }
                        val masterChecked = filteredTotal > 0 && filteredActive > 0
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                modifier = Modifier.clickable(enabled = !busy && filteredTotal > 0) {
                                    val enableNext = !masterChecked
                                    val targetSet = filteredItems.mapTo(HashSet()) { it.relPath }
                                    items = items.map {
                                        if (it.relPath in targetSet) toggleEnabledWithMemory(it, enableNext, savedActions, activePreset)
                                        else it
                                    }
                                }
                            ) {
                                Checkbox(
                                    checked = masterChecked,
                                    enabled = !busy && filteredTotal > 0,
                                    onCheckedChange = { enableNext ->
                                        val targetSet = filteredItems.mapTo(HashSet()) { it.relPath }
                                        items = items.map {
                                            if (it.relPath in targetSet) toggleEnabledWithMemory(it, enableNext, savedActions, activePreset)
                                            else it
                                        }
                                    },
                                    colors = CheckboxDefaults.colors(checkedColor = AccentTeal, checkmarkColor = BgBase)
                                )
                                Text(
                                    "${tr(lang, "По фильтру", "Filtered")} ($filteredActive/$filteredTotal)",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = AccentTeal,
                                    fontWeight = FontWeight.SemiBold
                                )
                            }
                            TextButton(
                                enabled = !busy && filteredTotal > 0,
                                onClick = {
                                    selectedPaths = if (selectedPaths.isEmpty()) {
                                        filteredItems.mapTo(HashSet()) { it.relPath }
                                    } else emptySet()
                                }
                            ) {
                                Text(
                                    if (selectedPaths.isNotEmpty()) "${tr(lang, "Снять выд.", "Clear")} (${selectedPaths.size})"
                                    else tr(lang, "Выделить все", "Select all"),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = AccentTeal
                                )
                            }
                        }

                        val batchTargetSet = remember(selectedPaths, filteredItems) {
                            if (selectedPaths.isNotEmpty()) selectedPaths else filteredItems.mapTo(HashSet()) { it.relPath }
                        }
                        if (batchTargetSet.isNotEmpty()) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                listOf(
                                    "CopyLeftToRight" to tr(lang, "→ Вправо", "→ Right"),
                                    "CopyRightToLeft" to tr(lang, "← Влево", "← Left"),
                                    "MoveRight" to tr(lang, "=> Перенос", "=> Move"),
                                    "Skip" to tr(lang, "× Пропуск", "× Skip"),
                                    "DeleteRight" to tr(lang, "Удал. П", "Del R"),
                                    "Preset" to tr(lang, "↺ Пресет", "↺ Preset")
                                ).forEach { (opKey, opLbl) ->
                                    OutlinedButton(
                                        enabled = !busy,
                                        onClick = {
                                            items = items.map {
                                                if (it.relPath in batchTargetSet) {
                                                    applyBatchOpAndroid(it, opKey, savedActions, activePreset)
                                                } else it
                                            }
                                        },
                                        contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp),
                                        border = if (opKey == "DeleteRight") BorderStroke(1.dp, StatusRed) else CardBorder
                                    ) {
                                        Text(
                                            opLbl,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = if (opKey == "DeleteRight") StatusRed else TextMain
                                        )
                                    }
                                }
                            }
                        }
                    }

                    Button(
                        onClick = {
                            if (pendingDeletes > 0) showDeleteConfirm = true else runExecute()
                        },
                        enabled = !busy && actionableCount > 0,
                        modifier = Modifier.fillMaxWidth(),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = if (pendingDeletes > 0) AccentRed else AccentTeal,
                            contentColor = if (pendingDeletes > 0) TextMain else BgBase
                        )
                    ) {
                        Text(
                            if (pendingDeletes > 0) "${tr(lang, "Синхронизировать", "Sync Now")} ($actionableCount, $pendingDeletes ${tr(lang, "удал.", "del")}!)"
                            else "${tr(lang, "Синхронизировать", "Sync Now")} ($actionableCount)",
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                }
            }

            itemsIndexed(
                items = filteredItems,
                key = { _, it -> it.relPath },
                contentType = { _, _ -> "cmp_item" }
            ) { _, item ->
                val accent = statusColor(item.status, item.action)
                val badge = actionBadgeLabel(item.status, item.action, lang)
                val isSelected = item.relPath in selectedPaths
                val isEnabled = item.action != "Skip"
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(CardShape)
                        .background(if (isSelected) BgElevated else BgSurface)
                        .border(
                            if (isSelected) BorderStroke(1.5.dp, AccentTeal) else CardBorder,
                            CardShape
                        )
                        .clickable(enabled = !busy) {
                            selectedPaths = if (isSelected) selectedPaths - item.relPath else selectedPaths + item.relPath
                        }
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Checkbox(
                        checked = isEnabled,
                        enabled = !busy && item.status != "Identical",
                        onCheckedChange = { en ->
                            items = items.map {
                                if (it.relPath == item.relPath) toggleEnabledWithMemory(it, en, savedActions, activePreset)
                                else it
                            }
                        },
                        colors = CheckboxDefaults.colors(checkedColor = AccentTeal, checkmarkColor = BgBase)
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(item.relPath, color = TextMain, style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.Medium)
                        item.legacyRightPath?.let { legacy ->
                            Text(
                                "${tr(lang, "Легаси", "Legacy")}: $legacy",
                                color = AccentTeal,
                                style = MaterialTheme.typography.labelSmall
                            )
                        }
                        Text(
                            "L: ${item.left?.let { formatSizeShort(it.size) } ?: "—"}   |   R: ${item.right?.let { formatSizeShort(it.size) } ?: "—"}",
                            color = TextMuted,
                            style = MaterialTheme.typography.labelSmall
                        )
                    }
                    Surface(
                        color = BgElevated,
                        shape = RoundedCornerShape(6.dp),
                        border = BorderStroke(1.dp, accent),
                        modifier = Modifier.clickable(enabled = !busy) {
                            val nextAct = cycleItemAction(item.status, item.action)
                            if (nextAct == "Skip") savedActions.remove(item.relPath)
                            items = items.map { if (it.relPath == item.relPath) updateItemAction(it, nextAct) else it }
                        }
                    ) {
                        Text(
                            text = badge,
                            color = accent,
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 5.dp)
                        )
                    }
                }
            }
        }
    }
}
