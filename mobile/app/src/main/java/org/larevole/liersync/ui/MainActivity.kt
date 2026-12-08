// LierSync — Copyright (C) 2026 LaRevole (LaRCorp) — GPL-3.0-only
package org.larevole.liersync.ui

import android.Manifest
import android.app.Activity
import android.app.DownloadManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PowerManager
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import org.larevole.liersync.nativebridge.LierSyncNative
import org.larevole.liersync.nativebridge.NodeInfo
import org.larevole.liersync.service.BluetoothSyncManager
import org.larevole.liersync.service.LierSyncService
import org.larevole.liersync.service.LierSyncState
import org.larevole.liersync.service.LogEntry
import org.larevole.liersync.service.MobileSharedFolder
import org.larevole.liersync.service.PendingIncomingOffer
import org.larevole.liersync.service.tr
import java.io.File

internal val BgBase = Color(0xFF121316)
internal val BgSurface = Color(0xFF1A1B20)
internal val BgElevated = Color(0xFF24262E)
internal val BorderSubtle = Color(0xFF333642)
internal val AccentTeal = Color(0xFF39C5BB)
internal val AccentRed = Color(0xFF8B0000)
internal val TextMain = Color(0xFFE0E2EC)
internal val TextMuted = Color(0xFF9EA2B0)

internal val CardBorder = BorderStroke(1.dp, BorderSubtle)
internal val TealBorder = BorderStroke(1.dp, AccentTeal)
internal val CardShape = RoundedCornerShape(10.dp)

private val LierThemeColors = darkColorScheme(
    primary = AccentTeal,
    onPrimary = BgBase,
    secondary = AccentRed,
    onSecondary = TextMain,
    background = BgBase,
    surface = BgSurface,
    surfaceVariant = BgElevated,
    onBackground = TextMain,
    onSurface = TextMain,
    onSurfaceVariant = TextMuted,
    outline = BorderSubtle,
    error = Color(0xFFA81313)
)

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val perms = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                add(Manifest.permission.BLUETOOTH_CONNECT)
                add(Manifest.permission.BLUETOOTH_SCAN)
            }
        }
        if (perms.isNotEmpty()) {
            registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {}
                .launch(perms.toTypedArray())
        }

        val svcIntent = Intent(this, LierSyncService::class.java)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            startForegroundService(svcIntent)
        } else {
            startService(svcIntent)
        }

        setContent {
            MaterialTheme(colorScheme = LierThemeColors) {
                LierSyncMobileApp()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        LierSyncState.setUiVisible(true)
    }

    override fun onStop() {
        LierSyncState.setUiVisible(false)
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            LierSyncService.checkClipboardIfAuto(this)
        }
    }
}

private fun formatMyAddress(nodeInfo: NodeInfo?, lang: String = LierSyncState.language.value): String {
    if (nodeInfo == null) return tr(lang, "Определение...", "Detecting...")
    val ip = nodeInfo.localIps.firstOrNull() ?: "127.0.0.1"
    return "$ip:${nodeInfo.p2pPort}"
}

internal fun copyToPhoneClipboard(context: Context, text: String, label: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
    cm?.setPrimaryClip(ClipData.newPlainText(label, text))
    LierSyncState.addLog("${tr(LierSyncState.language.value, "Скопировано", "Copied")}: $text")
}

@Composable
fun LierSyncMobileApp() {
    var selectedTab by remember { mutableIntStateOf(0) }
    var showSettings by remember { mutableStateOf(false) }
    var showAbout by remember { mutableStateOf(false) }
    val lang by LierSyncState.language.collectAsState()
    val pendingIncoming by LierSyncState.pendingIncoming.collectAsState()

    pendingIncoming.firstOrNull()?.let { offer ->
        IncomingApprovalDialog(
            offer = offer,
            pendingCount = pendingIncoming.size,
            lang = lang
        )
    }

    if (showSettings) {
        SettingsDialog(lang = lang, onDismiss = { showSettings = false })
    }

    if (showAbout) {
        AboutDialog(lang = lang, onDismiss = { showAbout = false })
    }

    Scaffold(
        modifier = Modifier
            .fillMaxSize()
            .background(BgBase)
            .statusBarsPadding()
            .navigationBarsPadding(),
        containerColor = BgBase,
        topBar = {
            LierTopBar(
                lang = lang,
                onOpenSettings = { showSettings = true },
                onOpenAbout = { showAbout = true }
            )
        },
        bottomBar = {
            NavigationBar(containerColor = BgSurface) {
                val itemColors = NavigationBarItemDefaults.colors(
                    selectedIconColor = AccentTeal,
                    selectedTextColor = AccentTeal,
                    indicatorColor = BgElevated,
                    unselectedIconColor = TextMuted,
                    unselectedTextColor = TextMuted
                )
                NavigationBarItem(
                    selected = selectedTab == 0,
                    onClick = { selectedTab = 0 },
                    colors = itemColors,
                    icon = { Icon(LierIcons.Send, contentDescription = tr(lang, "Отправка", "Send"), modifier = Modifier.size(20.dp)) },
                    label = { Text(tr(lang, "Отпр.", "Send"), maxLines = 1, softWrap = false) }
                )
                NavigationBarItem(
                    selected = selectedTab == 1,
                    onClick = { selectedTab = 1 },
                    colors = itemColors,
                    icon = { Icon(LierIcons.Folder, contentDescription = tr(lang, "Разовая", "Once"), modifier = Modifier.size(20.dp)) },
                    label = { Text(tr(lang, "Разовая", "Once"), maxLines = 1, softWrap = false) }
                )
                NavigationBarItem(
                    selected = selectedTab == 2,
                    onClick = { selectedTab = 2 },
                    colors = itemColors,
                    icon = { Icon(LierIcons.Sync, contentDescription = tr(lang, "Автосинхр.", "Auto"), modifier = Modifier.size(20.dp)) },
                    label = { Text(tr(lang, "Авто", "Auto"), maxLines = 1, softWrap = false) }
                )
                NavigationBarItem(
                    selected = selectedTab == 3,
                    onClick = { selectedTab = 3 },
                    colors = itemColors,
                    icon = { Icon(LierIcons.Clipboard, contentDescription = tr(lang, "Буфер", "Clip"), modifier = Modifier.size(20.dp)) },
                    label = { Text(tr(lang, "Буфер", "Clip"), maxLines = 1, softWrap = false) }
                )
                NavigationBarItem(
                    selected = selectedTab == 4,
                    onClick = { selectedTab = 4 },
                    colors = itemColors,
                    icon = { Icon(LierIcons.Channels, contentDescription = tr(lang, "Каналы", "Links"), modifier = Modifier.size(20.dp)) },
                    label = { Text(tr(lang, "Каналы", "Links"), maxLines = 1, softWrap = false) }
                )
            }
        }
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .padding(horizontal = 12.dp)
        ) {
            when (selectedTab) {
                0 -> QuickSendScreen()
                1 -> OneTimeFolderSyncScreen()
                2 -> FolderSyncScreen()
                3 -> ClipboardScreen()
                4 -> ChannelsScreen()
            }
        }
    }
}

@Composable
private fun LierTopBar(
    lang: String,
    onOpenSettings: () -> Unit,
    onOpenAbout: () -> Unit
) {
    val context = LocalContext.current
    val nodeInfo by LierSyncState.nodeInfo.collectAsState()
    val peers by LierSyncState.peers.collectAsState()
    val myAddress = remember(nodeInfo, lang) { formatMyAddress(nodeInfo, lang) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 6.dp)
            .clip(CardShape)
            .background(BgSurface)
            .border(CardBorder, CardShape)
            .padding(horizontal = 12.dp, vertical = 10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Image(
                        painter = painterResource(org.larevole.liersync.R.drawable.ic_logo),
                        contentDescription = "LierSync",
                        modifier = Modifier
                            .size(26.dp)
                            .clip(RoundedCornerShape(6.dp))
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "LierSync",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = TextMain
                    )
                    Spacer(Modifier.width(6.dp))
                    Surface(
                        color = BgElevated,
                        shape = RoundedCornerShape(4.dp),
                        border = BorderStroke(1.dp, AccentTeal.copy(alpha = 0.35f))
                    ) {
                        Text(
                            "v1.5",
                            color = AccentTeal,
                            style = MaterialTheme.typography.labelSmall,
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp)
                        )
                    }
                }
                Spacer(Modifier.height(2.dp))
                Text(
                    "${tr(lang, "Мой адрес", "My address")}: $myAddress · ${tr(lang, "Пиров", "Peers")}: ${peers.size}",
                    style = MaterialTheme.typography.bodySmall,
                    color = AccentTeal
                )
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = { copyToPhoneClipboard(context, myAddress, "LierSync Address") }) {
                    Icon(
                        imageVector = LierIcons.Copy,
                        contentDescription = tr(lang, "Копировать адрес", "Copy address"),
                        tint = TextMain,
                        modifier = Modifier.size(18.dp)
                    )
                }
                IconButton(onClick = onOpenSettings) {
                    Icon(
                        imageVector = Icons.Rounded.Settings,
                        contentDescription = tr(lang, "Настройки", "Settings"),
                        tint = TextMain,
                        modifier = Modifier.size(19.dp)
                    )
                }
                IconButton(onClick = onOpenAbout) {
                    Icon(
                        imageVector = Icons.Rounded.Info,
                        contentDescription = tr(lang, "О программе", "About"),
                        tint = TextMuted,
                        modifier = Modifier.size(19.dp)
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SettingsDialog(lang: String, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val autoClip by LierSyncState.autoClipboard.collectAsState()
    val ecoBackground by LierSyncState.ecoBackground.collectAsState()
    val encryptTransport by LierSyncState.encryptTransport.collectAsState()
    val whitelistOnly by LierSyncState.whitelistOnly.collectAsState()
    val pairingPin by LierSyncState.pairingPin.collectAsState()
    val trustedPeers by LierSyncState.trustedPeers.collectAsState()
    val targetAddr by LierSyncState.targetAddr.collectAsState()
    val incomingPolicy by LierSyncState.incomingPolicy.collectAsState()
    val confirmOutgoing by LierSyncState.confirmOutgoingSend.collectAsState()
    var pairPinInput by remember { mutableStateOf("") }
    var pairStatus by remember { mutableStateOf("") }
    val settingsScope = rememberCoroutineScope()
    val pm = remember(context) { context.getSystemService(Context.POWER_SERVICE) as? PowerManager }
    var ignoringBatteryOpt by remember {
        mutableStateOf(
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                pm?.isIgnoringBatteryOptimizations(context.packageName) == true
            } else {
                true
            }
        )
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = BgSurface,
        title = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(
                    imageVector = Icons.Rounded.Settings,
                    contentDescription = null,
                    tint = AccentTeal,
                    modifier = Modifier.size(22.dp)
                )
                Spacer(Modifier.width(8.dp))
                Text(tr(lang, "Настройки", "Settings"), color = TextMain)
            }
        },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Text(
                    tr(lang, "Язык интерфейса", "Interface Language"),
                    color = TextMain,
                    fontWeight = FontWeight.SemiBold
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = lang == "ru",
                        onClick = { LierSyncState.setLanguage("ru") },
                        label = { Text("Русский") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = AccentTeal,
                            selectedLabelColor = BgBase
                        )
                    )
                    FilterChip(
                        selected = lang == "en",
                        onClick = { LierSyncState.setLanguage("en") },
                        label = { Text("English") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = AccentTeal,
                            selectedLabelColor = BgBase
                        )
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        tr(lang, "Автосинхронизация буфера", "Auto-sync clipboard"),
                        color = TextMain,
                        modifier = Modifier.weight(1f)
                    )
                    Switch(
                        checked = autoClip,
                        onCheckedChange = { LierSyncState.setAutoClipboard(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            tr(lang, "Экономичный фон (батарея)", "Eco background (battery saver)"),
                            color = TextMain
                        )
                        Text(
                            tr(
                                lang,
                                "Редкий discovery + FileObserver (приём и буфер работают мгновенно)",
                                "Low-rate discovery + FileObserver (receives & clipboard stay instant)"
                            ),
                            style = MaterialTheme.typography.labelSmall,
                            color = TextMuted
                        )
                    }
                    Switch(
                        checked = ecoBackground,
                        onCheckedChange = { LierSyncState.setEcoBackground(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M && !ignoringBatteryOpt) {
                    OutlinedButton(
                        onClick = {
                            val intent = Intent(
                                Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                                Uri.parse("package:${context.packageName}")
                            )
                            runCatching { context.startActivity(intent) }
                            ignoringBatteryOpt = pm?.isIgnoringBatteryOptimizations(context.packageName) == true
                        },
                        border = TealBorder,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Text(
                            tr(
                                lang,
                                "Не ограничивать заряд батареи (для долгой работы в фоне)",
                                "Disable battery optimization (stay alive in background)"
                            ),
                            color = AccentTeal,
                            style = MaterialTheme.typography.labelMedium
                        )
                    }
                } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    Text(
                        tr(
                            lang,
                            "✓ Оптимизация батареи отключена — сервис не усыпляется системой",
                            "✓ Battery optimization disabled — background service stays alive"
                        ),
                        style = MaterialTheme.typography.labelSmall,
                        color = AccentTeal
                    )
                }

                Text(
                    tr(lang, "Безопасность и сопряжение", "Security & Pairing"),
                    color = TextMain,
                    fontWeight = FontWeight.SemiBold
                )
                Text(
                    tr(lang, "Приём входящих файлов:", "Incoming files consent:"),
                    style = MaterialTheme.typography.labelMedium,
                    color = TextMuted
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf(
                        "ask_always" to tr(lang, "Спрашивать", "Ask always"),
                        "trusted_only" to tr(lang, "Доверенные", "Trusted only"),
                        "auto_accept" to tr(lang, "Автоприём", "Auto-accept")
                    ).forEach { (code, label) ->
                        FilterChip(
                            selected = incomingPolicy == code,
                            onClick = { LierSyncState.setIncomingPolicy(code) },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        tr(lang, "Подтверждать перед отправкой", "Confirm before sending"),
                        color = TextMain,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.weight(1f)
                    )
                    Switch(
                        checked = confirmOutgoing,
                        onCheckedChange = { LierSyncState.setConfirmOutgoingSend(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        tr(lang, "Шифрование (X25519 + ChaCha20)", "Encryption (X25519 + ChaCha20)"),
                        color = TextMain,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.weight(1f)
                    )
                    Switch(
                        checked = encryptTransport,
                        onCheckedChange = { LierSyncState.setEncryptTransport(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        tr(lang, "Только белый список", "Trusted whitelist only"),
                        color = TextMain,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.weight(1f)
                    )
                    Switch(
                        checked = whitelistOnly,
                        onCheckedChange = { LierSyncState.setWhitelistOnly(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        "${tr(lang, "Мой PIN", "My PIN")}: $pairingPin",
                        color = AccentTeal,
                        fontWeight = FontWeight.Bold
                    )
                    TextButton(onClick = { LierSyncState.rotatePairingPin() }) {
                        Text(tr(lang, "Новый PIN", "Rotate"), color = AccentTeal)
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = pairPinInput,
                        onValueChange = { s -> pairPinInput = s.filter { it.isDigit() }.take(8) },
                        label = { Text(tr(lang, "PIN ПК", "Peer PIN")) },
                        singleLine = true,
                        modifier = Modifier.weight(1f)
                    )
                    Button(
                        onClick = {
                            val pin = pairPinInput.trim()
                            val addr = LierSyncService.activeTargetAddrs().firstOrNull() ?: targetAddr
                            if (pin.isEmpty()) {
                                pairStatus = tr(lang, "Введите PIN", "Enter PIN")
                            } else {
                                pairStatus = tr(lang, "Сопряжение...", "Pairing...")
                                settingsScope.launch(Dispatchers.IO) {
                                    val res = LierSyncNative.pairWithPeerJson(addr, pin)
                                    val obj = runCatching { JSONObject(res) }.getOrNull()
                                    if (obj?.optBoolean("ok") == true) {
                                        val item = org.larevole.liersync.nativebridge.TrustedPeerItem(
                                            deviceId = obj.optString("device_id"),
                                            deviceName = obj.optString("device_name"),
                                            fingerprint = obj.optString("fingerprint"),
                                            addedAt = obj.optString("added_at")
                                        )
                                        LierSyncState.addTrustedPeer(item)
                                        pairStatus = "${tr(lang, "Сопряжено", "Paired")}: ${item.deviceName}"
                                    } else {
                                        pairStatus = "${tr(lang, "Ошибка", "Error")}: ${obj?.optString("error") ?: res}"
                                    }
                                }
                            }
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                    ) {
                        Text(tr(lang, "Сопрячь", "Pair"))
                    }
                }
                if (pairStatus.isNotEmpty()) {
                    Text(pairStatus, style = MaterialTheme.typography.labelSmall, color = AccentTeal)
                }
                if (trustedPeers.isNotEmpty()) {
                    Text(
                        tr(lang, "Доверенные устройства:", "Trusted devices:"),
                        style = MaterialTheme.typography.labelMedium,
                        color = TextMuted
                    )
                    trustedPeers.forEach { tp ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                "${tp.deviceName} (${tp.fingerprint})",
                                style = MaterialTheme.typography.bodySmall,
                                color = TextMain,
                                modifier = Modifier.weight(1f)
                            )
                            IconButton(onClick = { LierSyncState.removeTrustedPeer(tp.deviceId) }) {
                                Icon(LierIcons.Trash, contentDescription = null, tint = AccentRed, modifier = Modifier.size(16.dp))
                            }
                        }
                    }
                }

                BuiltInFtpServerCard(lang = lang)

                Text(
                    "${tr(lang, "Папка приёма", "Downloads folder")}: Download/LierSync",
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted
                )
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && !Environment.isExternalStorageManager()) {
                    OutlinedButton(
                        onClick = {
                            val intent = Intent(
                                Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                Uri.parse("package:${context.packageName}")
                            )
                            runCatching { context.startActivity(intent) }
                        },
                        border = TealBorder,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Text(
                            tr(
                                lang,
                                "Доступ ко всем папкам (опционально)",
                                "All-files folder access (optional)"
                            ),
                            color = AccentTeal,
                            style = MaterialTheme.typography.labelMedium
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text(tr(lang, "Закрыть", "Close"), color = AccentTeal)
            }
        }
    )
}

@Composable
private fun AboutDialog(lang: String, onDismiss: () -> Unit) {
    val nodeInfo by LierSyncState.nodeInfo.collectAsState()
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = BgSurface,
        title = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Image(
                    painter = painterResource(org.larevole.liersync.R.drawable.ic_logo),
                    contentDescription = "LierSync",
                    modifier = Modifier
                        .size(36.dp)
                        .clip(RoundedCornerShape(8.dp))
                )
                Spacer(Modifier.width(10.dp))
                Text(tr(lang, "О программе LierSync", "About LierSync"), color = TextMain)
            }
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("${tr(lang, "Версия", "Version")}: 1.5", color = AccentTeal, fontWeight = FontWeight.SemiBold)
                Text("${tr(lang, "Разработчик", "Developer")}: LaRevole (LaRCorp)", color = TextMain)
                Text("${tr(lang, "Лицензия", "License")}: GNU GPLv3 (GPL-3.0-only)", color = TextMuted)
                Text("${tr(lang, "Сохранение файлов", "Saved files")}: Download/LierSync", color = TextMuted)
                nodeInfo?.let {
                    Text("${tr(lang, "Узел", "Node")}: ${it.deviceName} (${it.fingerprint})", color = TextMuted)
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text(tr(lang, "Закрыть", "Close"), color = AccentTeal)
            }
        }
    )
}

@Composable
internal fun LierCard(content: @Composable () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(CardShape)
            .background(BgSurface)
            .border(CardBorder, CardShape)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        content()
    }
}

@Composable
private fun IncomingApprovalDialog(
    offer: PendingIncomingOffer,
    pendingCount: Int,
    lang: String
) {
    val displayName = offer.relPath ?: offer.fileName
    val sizeLabel = remember(offer.fileSize) {
        when {
            offer.fileSize >= 1024L * 1024L -> String.format(java.util.Locale.US, "%.2f MB", offer.fileSize / 1048576.0)
            offer.fileSize >= 1024L -> String.format(java.util.Locale.US, "%.1f KB", offer.fileSize / 1024.0)
            else -> "${offer.fileSize} B"
        }
    }
    AlertDialog(
        onDismissRequest = {},
        containerColor = BgSurface,
        title = {
            Text(
                "${tr(lang, "Входящий файл", "Incoming file")} (${offer.medium})",
                color = TextMain
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    "${tr(lang, "Отправитель", "From")}: ${offer.fromPeer}",
                    color = AccentTeal,
                    fontWeight = FontWeight.SemiBold
                )
                Text(
                    if (offer.peerTrusted) {
                        tr(lang, "✓ Доверенное устройство", "✓ Trusted device")
                    } else {
                        tr(lang, "⚠ Неизвестный отправитель", "⚠ Unknown sender")
                    },
                    style = MaterialTheme.typography.labelSmall,
                    color = if (offer.peerTrusted) AccentTeal else AccentRed
                )
                Text("$displayName ($sizeLabel)", color = TextMain)
                if (pendingCount > 1) {
                    Text(
                        "${tr(lang, "Ещё в очереди", "More pending")}: ${pendingCount - 1}",
                        style = MaterialTheme.typography.labelSmall,
                        color = TextMuted
                    )
                }
            }
        },
        confirmButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TextButton(onClick = { LierSyncState.respondIncomingOffer(offer.transferId, true) }) {
                    Text(tr(lang, "Принять", "Accept"), color = AccentTeal)
                }
                Button(
                    onClick = { LierSyncState.respondIncomingOfferAll(offer.fromPeer, true) },
                    colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                ) {
                    Text(tr(lang, "Принять все", "Accept all"))
                }
            }
        },
        dismissButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                TextButton(onClick = { LierSyncState.respondIncomingOfferAll(offer.fromPeer, false) }) {
                    Text(tr(lang, "Отклонить все", "Reject all"), color = AccentRed)
                }
                TextButton(onClick = { LierSyncState.respondIncomingOffer(offer.transferId, false) }) {
                    Text(tr(lang, "Отклонить", "Reject"), color = TextMuted)
                }
            }
        }
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun QuickSendScreen() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val peers by LierSyncState.peers.collectAsState()
    val targetAddr by LierSyncState.targetAddr.collectAsState()
    val btDevices by LierSyncState.btDevices.collectAsState()
    val selectedBtMac by LierSyncState.selectedBtMac.collectAsState()
    val incomingPolicy by LierSyncState.incomingPolicy.collectAsState()
    val confirmOutgoing by LierSyncState.confirmOutgoingSend.collectAsState()
    val transferHistory by LierSyncState.transferHistory.collectAsState()
    val logs by LierSyncState.logs.collectAsState()
    val pendingShare by LierSyncState.pendingShareFiles.collectAsState()
    val lang by LierSyncState.language.collectAsState()
    val sendQueue = remember { mutableStateListOf<String>() }
    var qsMode by remember { mutableStateOf("peer") } // "peer" | "bluetooth" | "ftp" | "local"
    var ftpHost by remember { mutableStateOf("192.168.43.1") }
    var ftpPort by remember { mutableStateOf("2121") }
    var ftpUser by remember { mutableStateOf("") }
    var ftpPass by remember { mutableStateOf("") }
    var ftpPath by remember { mutableStateOf("/") }
    var localTargetDir by remember { mutableStateOf("") }
    var localTargetSafUri by remember { mutableStateOf<String?>(null) }
    var showOutgoingConfirm by remember { mutableStateOf(false) }
    var pingStatus by remember { mutableStateOf("") }
    var historySearch by remember { mutableStateOf("") }
    var historyFilter by remember { mutableStateOf("all") }
    val trustedPeers by LierSyncState.trustedPeers.collectAsState()

    val localFolderPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }
            scope.launch(Dispatchers.IO) {
                val (resolved, safStr) = LierSyncService.resolvePickedFolder(context, uri, "qs_local")
                withContext(Dispatchers.Main) {
                    localTargetDir = resolved
                    localTargetSafUri = safStr
                }
            }
        }
    }

    val qsFtpJson = remember(ftpHost, ftpPort, ftpUser, ftpPass, ftpPath) {
        JSONObject().apply {
            put("host", ftpHost.trim())
            put("port", ftpPort.toIntOrNull() ?: 2121)
            put("username", ftpUser.trim())
            put("password", ftpPass)
            put("remote_dir", ftpPath.ifBlank { "/" })
        }.toString()
    }

    val qsDisplayTarget = remember(qsMode, targetAddr, selectedBtMac, btDevices, ftpHost, ftpPort, ftpPath, localTargetDir) {
        when (qsMode) {
            "bluetooth" -> btDevices.firstOrNull { it.mac == selectedBtMac }?.let { "BT: ${it.name}" } ?: selectedBtMac
            "ftp" -> "ftp://${ftpHost.trim()}:$ftpPort${ftpPath.ifBlank { "/" }}"
            "local" -> localTargetDir.ifBlank { "-" }
            else -> targetAddr
        }
    }

    val qsReady = when (qsMode) {
        "bluetooth" -> selectedBtMac.isNotBlank()
        "ftp" -> ftpHost.isNotBlank() && (ftpPort.toIntOrNull() ?: 0) > 0
        "local" -> localTargetDir.isNotBlank()
        else -> targetAddr.isNotBlank()
    }

    val dispatchQuickSend: () -> Unit = {
        val paths = sendQueue.toList()
        when (qsMode) {
            "bluetooth" -> LierSyncService.sendQuickModeAsync(context, "bluetooth", selectedBtMac, "{}", paths, qsDisplayTarget)
            "ftp" -> LierSyncService.sendQuickModeAsync(context, "ftp", "", qsFtpJson, paths, qsDisplayTarget)
            "local" -> {
                LierSyncService.sendQuickModeAsync(context, "local", localTargetDir, "{}", paths, qsDisplayTarget)
                localTargetSafUri?.let { uriStr ->
                    scope.launch(Dispatchers.IO) {
                        kotlinx.coroutines.delay(800L)
                        LierSyncService.mirrorLocalToSaf(context, File(localTargetDir), Uri.parse(uriStr))
                    }
                }
            }
            else -> LierSyncService.sendQuickModeAsync(context, "peer", targetAddr, "{}", paths, qsDisplayTarget)
        }
    }

    if (showOutgoingConfirm) {
        AlertDialog(
            onDismissRequest = { showOutgoingConfirm = false },
            containerColor = BgSurface,
            title = { Text(tr(lang, "Подтвердите отправку", "Confirm Outgoing Send"), color = TextMain) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text("${tr(lang, "Файлов в очереди", "Queued files")}: ${sendQueue.size}", color = TextMain)
                    Text("${tr(lang, "Получатель", "Target")}: $qsDisplayTarget", color = AccentTeal)
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        showOutgoingConfirm = false
                        dispatchQuickSend()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                ) {
                    Text(tr(lang, "Отправить", "Send now"))
                }
            },
            dismissButton = {
                TextButton(onClick = { showOutgoingConfirm = false }) {
                    Text(tr(lang, "Отмена", "Cancel"), color = TextMuted)
                }
            }
        )
    }

    LaunchedEffect(pendingShare) {
        if (pendingShare.isNotEmpty()) {
            for (p in LierSyncState.consumePendingShareFiles()) {
                if (!sendQueue.contains(p)) sendQueue.add(p)
            }
        }
    }

    val multiFilePicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments()
    ) { uris ->
        for (uri in uris) {
            copyUriToStaging(context, uri)?.let { path ->
                if (!sendQueue.contains(path)) sendQueue.add(path)
            }
        }
    }

    val filteredHistory = remember(transferHistory, historySearch, historyFilter) {
        val needle = historySearch.trim()
        transferHistory.filter { item ->
            val matchesFilter = when (historyFilter) {
                "sent" -> item.isSent
                "recv" -> !item.isSent
                else -> true
            }
            val matchesSearch = needle.isEmpty() ||
                item.fileName.contains(needle, ignoreCase = true) ||
                item.peer.contains(needle, ignoreCase = true)
            matchesFilter && matchesSearch
        }.take(25)
    }

    val recentLogs = remember(logs) { logs.take(20) }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item(key = "qs_recipient", contentType = "qs_card") {
            LierCard {
                Text(
                    tr(lang, "1. Получатель и способ передачи", "1. Recipient & Transfer Channel"),
                    fontWeight = FontWeight.SemiBold,
                    color = TextMain
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf(
                        "peer" to tr(lang, "Пир (P2P)", "Peer (P2P)"),
                        "bluetooth" to "Bluetooth",
                        "ftp" to "FTP",
                        "local" to tr(lang, "Локальная", "Local")
                    ).forEach { (m, label) ->
                        FilterChip(
                            selected = qsMode == m,
                            onClick = {
                                qsMode = m
                                if (m == "bluetooth") {
                                    LierSyncState.setBtDevices(BluetoothSyncManager.listPairedDevices(context))
                                }
                            },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                when (qsMode) {
                    "bluetooth" -> {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text("Bluetooth RFCOMM SPP", color = TextMain, style = MaterialTheme.typography.bodySmall)
                            TextButton(onClick = { LierSyncState.setBtDevices(BluetoothSyncManager.listPairedDevices(context)) }) {
                                Text(tr(lang, "Обновить", "Refresh"), color = AccentTeal)
                            }
                        }
                        if (btDevices.isEmpty()) {
                            Text(
                                tr(lang, "Сопряжённых Bluetooth-устройств не найдено.", "No paired Bluetooth devices found."),
                                style = MaterialTheme.typography.bodySmall,
                                color = TextMuted
                            )
                        } else {
                            btDevices.forEach { dev ->
                                val selected = dev.mac == selectedBtMac
                                OutlinedButton(
                                    onClick = { LierSyncState.selectBtMac(dev.mac) },
                                    modifier = Modifier.fillMaxWidth(),
                                    border = if (selected) TealBorder else CardBorder
                                ) {
                                    Text("${dev.name} — ${dev.mac}", color = if (selected) AccentTeal else TextMain)
                                }
                            }
                        }
                    }
                    "ftp" -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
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
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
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
                                label = { Text(tr(lang, "Пароль", "Password")) },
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
                    "local" -> Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedTextField(
                            value = localTargetDir,
                            onValueChange = {
                                localTargetDir = it
                                localTargetSafUri = null
                            },
                            label = { Text(tr(lang, "Папка назначения / источник", "Target / source folder")) },
                            singleLine = true,
                            modifier = Modifier.weight(1f)
                        )
                        OutlinedButton(onClick = { localFolderPicker.launch(null) }) {
                            Icon(LierIcons.Folder, contentDescription = null, modifier = Modifier.size(16.dp))
                        }
                    }
                    else -> {
                        if (peers.isEmpty()) {
                            Text(
                                tr(
                                    lang,
                                    "Устройства в сети появятся автоматически, либо введите адрес с ПК.",
                                    "Devices on your network appear automatically, or enter the PC address."
                                ),
                                style = MaterialTheme.typography.bodySmall,
                                color = TextMuted
                            )
                        } else {
                            peers.forEach { peer ->
                                val isSelected = peer.addr == targetAddr
                                val isTrusted = trustedPeers.any { it.deviceId == peer.deviceId || it.deviceName == peer.deviceName }
                                val trustLabel = if (isTrusted) tr(lang, " · Доверенный", " · Trusted") else ""
                                OutlinedButton(
                                    onClick = { LierSyncState.setTargetAddr(peer.addr) },
                                    modifier = Modifier.fillMaxWidth(),
                                    border = if (isSelected) TealBorder else CardBorder
                                ) {
                                    if (isSelected) {
                                        Icon(
                                            Icons.Rounded.CheckCircle,
                                            contentDescription = null,
                                            tint = AccentTeal,
                                            modifier = Modifier.size(16.dp)
                                        )
                                        Spacer(Modifier.width(6.dp))
                                    }
                                    Text(
                                        "● ${peer.deviceName} (${peer.os}) — ${peer.addr}$trustLabel",
                                        color = if (isSelected) AccentTeal else TextMain
                                    )
                                }
                            }
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            OutlinedTextField(
                                value = targetAddr,
                                onValueChange = { LierSyncState.setTargetAddr(it) },
                                label = { Text(tr(lang, "IP:порт получателя", "Recipient IP:port")) },
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                            OutlinedButton(onClick = {
                                pingStatus = tr(lang, "Проверка...", "Checking...")
                                scope.launch(Dispatchers.IO) {
                                    val raw = LierSyncNative.pingPeerJson(targetAddr)
                                    val obj = runCatching { JSONObject(raw) }.getOrNull()
                                    pingStatus = if (obj?.optBoolean("ok") == true) {
                                        "${obj.optString("device_name")} · ${obj.optLong("latency_ms")} ${tr(lang, "мс", "ms")}"
                                    } else {
                                        obj?.optString("error") ?: raw
                                    }
                                }
                            }) {
                                Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(16.dp))
                            }
                        }
                        if (pingStatus.isNotEmpty()) {
                            Text("${tr(lang, "Связь", "Link")}: $pingStatus", style = MaterialTheme.typography.bodySmall, color = AccentTeal)
                        }
                    }
                }
                Text(
                    tr(lang, "Согласие на приём входящих:", "Incoming consent:"),
                    style = MaterialTheme.typography.labelSmall,
                    color = TextMuted
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf(
                        "ask_always" to tr(lang, "Спрашивать", "Ask"),
                        "trusted_only" to tr(lang, "Доверенные", "Trusted"),
                        "auto_accept" to tr(lang, "Авто", "Auto")
                    ).forEach { (code, label) ->
                        FilterChip(
                            selected = incomingPolicy == code,
                            onClick = { LierSyncState.setIncomingPolicy(code) },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        tr(lang, "Подтверждать отправку", "Confirm before sending"),
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMain
                    )
                    Switch(
                        checked = confirmOutgoing,
                        onCheckedChange = { LierSyncState.setConfirmOutgoingSend(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
            }
        }

        item(key = "qs_files", contentType = "qs_card") {
            LierCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column {
                        Text(tr(lang, "2. Файлы", "2. Files"), fontWeight = FontWeight.SemiBold, color = TextMain)
                        Text("Download/LierSync", style = MaterialTheme.typography.labelSmall, color = TextMuted)
                    }
                    OutlinedButton(onClick = { openDownloadsFolder(context) }) {
                        Icon(LierIcons.Folder, contentDescription = null, modifier = Modifier.size(15.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Загрузки", "Downloads"))
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = { multiFilePicker.launch(arrayOf("*/*")) },
                        colors = ButtonDefaults.buttonColors(containerColor = BgElevated, contentColor = TextMain)
                    ) {
                        Icon(LierIcons.FileDoc, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(tr(lang, "Выбрать файлы", "Pick files"))
                    }
                    Button(
                        onClick = { sendQueue.clear() },
                        colors = ButtonDefaults.buttonColors(containerColor = AccentRed, contentColor = TextMain)
                    ) {
                        Icon(LierIcons.Trash, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("${tr(lang, "Очистить", "Clear")} (${sendQueue.size})")
                    }
                }
                sendQueue.forEach { path ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(LierIcons.FileDoc, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(15.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(File(path).name, style = MaterialTheme.typography.bodySmall, color = TextMain)
                    }
                }
                Button(
                    onClick = {
                        if (confirmOutgoing) {
                            showOutgoingConfirm = true
                        } else {
                            dispatchQuickSend()
                        }
                    },
                    enabled = sendQueue.isNotEmpty() && qsReady,
                    modifier = Modifier.fillMaxWidth(),
                    colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                ) {
                    Icon(LierIcons.Send, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("${tr(lang, "Отправить всё", "Send all")} (${sendQueue.size})", fontWeight = FontWeight.SemiBold)
                }
                if (qsMode == "ftp" || qsMode == "local") {
                    OutlinedButton(
                        onClick = {
                            when (qsMode) {
                                "ftp" -> LierSyncService.pullQuickModeAsync(context, "ftp", "", qsFtpJson, qsDisplayTarget)
                                "local" -> LierSyncService.pullQuickModeAsync(context, "local", localTargetDir, "{}", qsDisplayTarget)
                            }
                        },
                        enabled = qsReady,
                        border = TealBorder,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Icon(LierIcons.ArrowDown, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(tr(lang, "Получить в Download/LierSync", "Pull to Download/LierSync"), color = AccentTeal)
                    }
                }
            }
        }

        if (transferHistory.isNotEmpty()) {
            item(key = "qs_hist_header", contentType = "qs_hist_header") {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(tr(lang, "История передач", "Transfer history"), fontWeight = FontWeight.SemiBold, color = TextMain)
                        TextButton(onClick = { LierSyncState.clearTransferHistory() }) {
                            Text(tr(lang, "Очистить", "Clear"), color = TextMuted)
                        }
                    }
                    OutlinedTextField(
                        value = historySearch,
                        onValueChange = { historySearch = it },
                        label = { Text(tr(lang, "Поиск по файлу или пиру", "Search file or peer")) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf(
                            "all" to tr(lang, "Все", "All"),
                            "sent" to tr(lang, "Отпр.", "Sent"),
                            "recv" to tr(lang, "Получ.", "Recv")
                        ).forEach { (key, label) ->
                            FilterChip(
                                selected = historyFilter == key,
                                onClick = { historyFilter = key },
                                label = { Text(label) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                        }
                    }
                }
            }
            items(
                items = filteredHistory,
                key = { it.id },
                contentType = { "qs_hist_item" }
            ) { item ->
                LierCard {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.weight(1f)) {
                            Icon(
                                if (item.isSent) LierIcons.ArrowUp else LierIcons.ArrowDown,
                                contentDescription = null,
                                tint = if (item.isSent) AccentRed else AccentTeal,
                                modifier = Modifier.size(15.dp)
                            )
                            Spacer(Modifier.width(8.dp))
                            Column {
                                Text(item.fileName, fontWeight = FontWeight.SemiBold, color = TextMain)
                                Text(
                                    "${item.time} · ${if (item.isSent) tr(lang, "Отпр.", "Sent") else tr(lang, "Получ.", "Recv")} · ${item.peer}",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = TextMuted
                                )
                            }
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            if (!item.isSent) {
                                Button(
                                    onClick = { openReceivedFile(context, item.contentUri, item.fileName) },
                                    colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                                ) {
                                    Text(tr(lang, "Открыть", "Open"))
                                }
                            }
                            OutlinedButton(onClick = { openDownloadsFolder(context) }) {
                                Text(tr(lang, "Папка", "Folder"))
                            }
                        }
                    }
                }
            }
        }

        item(key = "qs_logs_header", contentType = "qs_logs_header") {
            Text(tr(lang, "Журнал событий", "Event log"), fontWeight = FontWeight.SemiBold, color = TextMain)
        }
        items(
            items = recentLogs,
            key = { it.id },
            contentType = { "qs_log_row" }
        ) { entry ->
            Text(entry.text, style = MaterialTheme.typography.bodySmall, color = TextMuted)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun FolderSyncScreen() {
    val context = LocalContext.current
    val folders by LierSyncState.sharedFolders.collectAsState()
    val peers by LierSyncState.peers.collectAsState()
    val targetAddr by LierSyncState.targetAddr.collectAsState()
    val lang by LierSyncState.language.collectAsState()
    var folderIdInput by remember { mutableStateOf("default") }
    var locationMode by remember { mutableStateOf("public") } // "public" | "app" | "custom"
    var pickedTreeUri by remember { mutableStateOf<Uri?>(null) }
    var pickedTreeLabel by remember { mutableStateOf("") }
    var selectedDirCode by remember { mutableStateOf("bidirectional") }
    var newTargetMode by remember { mutableStateOf("peer") } // "peer" | "local" | "ftp"
    var newPeerAddr by remember(targetAddr) { mutableStateOf(targetAddr) }
    var newLocalTargetPath by remember { mutableStateOf("") }
    var newLocalTargetSafUri by remember { mutableStateOf<String?>(null) }
    var newFtpHost by remember { mutableStateOf("192.168.43.1") }
    var newFtpPort by remember { mutableStateOf("2121") }
    var newFtpUser by remember { mutableStateOf("") }
    var newFtpPass by remember { mutableStateOf("") }
    var newFtpPath by remember { mutableStateOf("/") }
    var newConflictPolicy by remember { mutableStateOf("keep_both") }
    var newLegacyPolicy by remember { mutableStateOf("keep") }
    val scope = rememberCoroutineScope()

    val rightLocalTreePicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }
            scope.launch(Dispatchers.IO) {
                val (resolved, safStr) = LierSyncService.resolvePickedFolder(context, uri, "${folderIdInput.ifBlank { "default" }}_target")
                withContext(Dispatchers.Main) {
                    newLocalTargetPath = resolved
                    newLocalTargetSafUri = safStr
                }
            }
        }
    }

    val folderTreePicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocumentTree()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }
            val docId = runCatching { DocumentsContract.getTreeDocumentId(uri) }.getOrNull().orEmpty()
            pickedTreeUri = uri
            pickedTreeLabel = docId.ifBlank { uri.lastPathSegment ?: tr(lang, "Выбранная папка", "Selected folder") }
            locationMode = "custom"
        }
    }

    val directionOptions = remember(lang) {
        listOf(
            "bidirectional" to tr(lang, "Общая", "Both"),
            "send_only" to tr(lang, "Отправитель", "Send only"),
            "receive_only" to tr(lang, "Получатель", "Receive only")
        )
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item(key = "sync_add", contentType = "sync_add") {
            LierCard {
                Text(tr(lang, "Общие папки (блоки 128 КБ)", "Shared Folders (128 KB blocks)"), fontWeight = FontWeight.SemiBold, color = TextMain)
                OutlinedTextField(
                    value = folderIdInput,
                    onValueChange = { folderIdInput = it },
                    label = { Text(tr(lang, "ID папки (одинаковый на ПК и телефоне)", "Folder ID (same on PC & phone)")) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                Text(tr(lang, "Расположение на телефоне:", "Location on phone:"), style = MaterialTheme.typography.labelMedium, color = TextMuted)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = locationMode == "public",
                        onClick = { locationMode = "public" },
                        label = { Text("Download/LierSync") },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = AccentTeal,
                            selectedLabelColor = BgBase
                        )
                    )
                    FilterChip(
                        selected = locationMode == "app",
                        onClick = { locationMode = "app" },
                        label = { Text(tr(lang, "Папка приложения", "App folder")) },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = AccentTeal,
                            selectedLabelColor = BgBase
                        )
                    )
                    FilterChip(
                        selected = locationMode == "custom",
                        onClick = { folderTreePicker.launch(pickedTreeUri) },
                        label = {
                            Text(
                                if (pickedTreeLabel.isNotBlank()) "${tr(lang, "Своя", "Custom")}: $pickedTreeLabel"
                                else tr(lang, "Выбрать свою папку...", "Choose custom folder...")
                            )
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = AccentTeal,
                            selectedLabelColor = BgBase
                        )
                    )
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && !Environment.isExternalStorageManager()) {
                    OutlinedButton(
                        onClick = {
                            val intent = Intent(
                                Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                                Uri.parse("package:${context.packageName}")
                            )
                            runCatching { context.startActivity(intent) }
                        },
                        border = TealBorder,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Text(
                            tr(
                                lang,
                                "Разрешить прямой доступ к любым папкам (опционально)",
                                "Grant direct access to any folder (optional)"
                            ),
                            color = AccentTeal,
                            style = MaterialTheme.typography.labelMedium
                        )
                    }
                }
                Text(tr(lang, "Направление:", "Direction:"), style = MaterialTheme.typography.labelMedium, color = TextMuted)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    directionOptions.forEach { (code, label) ->
                        FilterChip(
                            selected = selectedDirCode == code,
                            onClick = { selectedDirCode = code },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                Text(tr(lang, "Способ подключения:", "Connection mode:"), style = MaterialTheme.typography.labelMedium, color = TextMuted)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        "peer" to tr(lang, "Пир (P2P)", "Peer (P2P)"),
                        "local" to tr(lang, "Локальная", "Local"),
                        "ftp" to "FTP"
                    ).forEach { (m, label) ->
                        FilterChip(
                            selected = newTargetMode == m,
                            onClick = { newTargetMode = m },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                when (newTargetMode) {
                    "local" -> Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedTextField(
                            value = newLocalTargetPath,
                            onValueChange = {
                                newLocalTargetPath = it
                                newLocalTargetSafUri = null
                            },
                            label = { Text(tr(lang, "Целевая локальная папка", "Target local folder")) },
                            singleLine = true,
                            modifier = Modifier.weight(1f)
                        )
                        OutlinedButton(onClick = { rightLocalTreePicker.launch(null) }) {
                            Icon(LierIcons.Folder, contentDescription = null, modifier = Modifier.size(16.dp))
                        }
                    }
                    "ftp" -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            OutlinedTextField(
                                value = newFtpHost,
                                onValueChange = { newFtpHost = it },
                                label = { Text("FTP IP / Host") },
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                            OutlinedTextField(
                                value = newFtpPort,
                                onValueChange = { newFtpPort = it.filter { c -> c.isDigit() }.take(5) },
                                label = { Text(tr(lang, "Порт", "Port")) },
                                singleLine = true,
                                modifier = Modifier.width(86.dp)
                            )
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            OutlinedTextField(
                                value = newFtpUser,
                                onValueChange = { newFtpUser = it },
                                label = { Text(tr(lang, "Логин", "User")) },
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                            OutlinedTextField(
                                value = newFtpPass,
                                onValueChange = { newFtpPass = it },
                                label = { Text(tr(lang, "Пароль", "Password")) },
                                visualTransformation = PasswordVisualTransformation(),
                                singleLine = true,
                                modifier = Modifier.weight(1f)
                            )
                        }
                        OutlinedTextField(
                            value = newFtpPath,
                            onValueChange = { newFtpPath = it },
                            label = { Text(tr(lang, "Путь на FTP (/Music)", "FTP Path (/)")) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                    else -> Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (peers.isNotEmpty()) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                peers.forEach { p ->
                                    FilterChip(
                                        selected = newPeerAddr == p.addr,
                                        onClick = { newPeerAddr = p.addr },
                                        label = { Text("${p.deviceName} (${p.addr})") },
                                        colors = FilterChipDefaults.filterChipColors(
                                            selectedContainerColor = AccentTeal,
                                            selectedLabelColor = BgBase
                                        )
                                    )
                                }
                            }
                        }
                        OutlinedTextField(
                            value = newPeerAddr,
                            onValueChange = { newPeerAddr = it },
                            label = { Text(tr(lang, "Адрес пира (ip:47789)", "Peer address (ip:47789)")) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                }
                if (selectedDirCode != "bidirectional") {
                    Text(tr(lang, "Что делать со старыми/лишними файлами:", "Old/extra files policy:"), style = MaterialTheme.typography.labelMedium, color = TextMuted)
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf(
                            "keep" to tr(lang, "Не трогать", "Keep"),
                            "archive" to tr(lang, "В архив", "Archive"),
                            "delete" to tr(lang, "Удалять", "Delete")
                        ).forEach { (code, label) ->
                            FilterChip(
                                selected = newLegacyPolicy == code,
                                onClick = { newLegacyPolicy = code },
                                label = { Text(label) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                        }
                    }
                }
                Button(
                    onClick = {
                        val mode = locationMode
                        val customUri = pickedTreeUri
                        if (mode == "custom" && customUri == null) {
                            folderTreePicker.launch(null)
                            return@Button
                        }
                        val fid = folderIdInput.trim().ifEmpty { "default" }
                        val dirCode = selectedDirCode
                        val tMode = newTargetMode
                        val remote = newPeerAddr.trim()
                        val lTarget = newLocalTargetPath.trim()
                        val lSaf = newLocalTargetSafUri
                        val fHost = newFtpHost.trim()
                        val fPort = newFtpPort.toIntOrNull() ?: 2121
                        val fUser = newFtpUser.trim()
                        val fPass = newFtpPass
                        val fPath = newFtpPath.ifBlank { "/" }
                        val cPol = newConflictPolicy
                        val lPol = newLegacyPolicy
                        scope.launch(Dispatchers.IO) {
                            runCatching {
                                val (resolvedPath, safUriStr) = when (mode) {
                                    "custom" -> LierSyncService.resolvePickedFolder(context, customUri!!, fid)
                                    "public" -> {
                                        @Suppress("DEPRECATION")
                                        val publicDir = File(
                                            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                                            "LierSync/$fid"
                                        )
                                        val fallbackDir = File(
                                            context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)
                                                ?: context.filesDir,
                                            "LierSync_Folders/$fid"
                                        )
                                        val canPublic = (publicDir.exists() || publicDir.mkdirs()) && publicDir.canWrite()
                                        val chosen = if (canPublic) publicDir else fallbackDir.apply { mkdirs() }
                                        chosen.absolutePath to null
                                    }
                                    else -> {
                                        val appDir = File(context.filesDir, "LierSync_Folders/$fid").apply { mkdirs() }
                                        appDir.absolutePath to null
                                    }
                                }

                                LierSyncNative.registerSharedFolder(fid, resolvedPath)
                                val newFolder = MobileSharedFolder(
                                    id = fid,
                                    dirPath = resolvedPath,
                                    remoteAddr = remote,
                                    autoSync = true,
                                    directionCode = dirCode,
                                    status = tr(lang, "Авто", "Auto"),
                                    safTreeUri = safUriStr,
                                    targetMode = tMode,
                                    localTargetPath = lTarget,
                                    localTargetSafUri = lSaf,
                                    ftpHost = fHost,
                                    ftpPort = fPort,
                                    ftpUser = fUser,
                                    ftpPass = fPass,
                                    ftpPath = fPath,
                                    conflictPolicy = cPol,
                                    legacyPolicy = lPol
                                )
                                LierSyncState.addOrUpdateFolder(
                                    newFolder.copy(status = "${tr(lang, "Авто", "Auto")} · ${newFolder.directionLabel(lang)}")
                                )
                                val label = if (safUriStr != null) "$resolvedPath (SAF)" else resolvedPath
                                LierSyncState.addLog("${tr(lang, "Добавлена папка", "Added folder")} '$fid' [${newFolder.targetModeLabel(lang)}] ($label)")
                            }.onFailure { err ->
                                LierSyncState.addLog("${tr(lang, "Ошибка добавления папки", "Add folder error")}: ${err.message}")
                            }
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                    colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                ) {
                    Icon(LierIcons.Folder, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(tr(lang, "Добавить / Подключить папку", "Add / Connect folder"), fontWeight = FontWeight.SemiBold)
                }
            }
        }

        items(folders, key = { it.id }, contentType = { "sync_folder" }) { folder ->
            LierCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.weight(1f)) {
                        Icon(LierIcons.Folder, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Column {
                            Text("${folder.id} · [${folder.targetModeLabel(lang)}] ${folder.directionLabel(lang)}", fontWeight = FontWeight.Bold, color = TextMain)
                            Text(
                                "${tr(lang, "Цель", "Target")}: ${folder.targetSummary()}",
                                style = MaterialTheme.typography.labelSmall,
                                color = AccentTeal
                            )
                            Text(
                                if (folder.safTreeUri != null) "${folder.dirPath} (SAF)" else folder.dirPath,
                                style = MaterialTheme.typography.labelSmall,
                                color = TextMuted
                            )
                            Text(folder.status, style = MaterialTheme.typography.bodySmall, color = AccentTeal)
                        }
                    }
                    Switch(
                        checked = folder.autoSync,
                        onCheckedChange = { enabled ->
                            LierSyncState.addOrUpdateFolder(
                                folder.copy(
                                    autoSync = enabled,
                                    status = "${if (enabled) tr(lang, "Авто", "Auto") else tr(lang, "Ручной", "Manual")} · ${folder.directionLabel(lang)}"
                                )
                            )
                        },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    directionOptions.forEach { (code, label) ->
                        FilterChip(
                            selected = folder.directionCode == code,
                            onClick = {
                                val updated = folder.copy(directionCode = code)
                                LierSyncState.addOrUpdateFolder(
                                    updated.copy(
                                        status = "${if (updated.autoSync) tr(lang, "Авто", "Auto") else tr(lang, "Ручной", "Manual")} · ${updated.directionLabel(lang)}"
                                    )
                                )
                            },
                            label = { Text(label) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                if (folder.directionCode != "bidirectional") {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        listOf(
                            "keep" to tr(lang, "Не трогать", "Keep"),
                            "archive" to tr(lang, "В архив", "Archive"),
                            "delete" to tr(lang, "Удалять", "Delete")
                        ).forEach { (code, label) ->
                            FilterChip(
                                selected = folder.legacyPolicy == code,
                                onClick = { LierSyncState.addOrUpdateFolder(folder.copy(legacyPolicy = code)) },
                                label = { Text(label) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = AccentTeal,
                                    selectedLabelColor = BgBase
                                )
                            )
                        }
                    }
                    Text(
                        folder.legacyPolicyDescription(lang),
                        style = MaterialTheme.typography.labelSmall,
                        color = TextMuted
                    )
                }
                folder.preview?.let { p ->
                    val legacyHint = if (p.legacyCount > 0) {
                        " | ${tr(lang, "старые", "extra")} ${p.legacyCount}"
                    } else ""
                    Text(
                        "${tr(lang, "Сравнение", "Diff")}: ${tr(lang, "скачать", "download")} ${p.toDownload} | ${tr(lang, "отдать", "upload")} ${p.toUpload} | ${tr(lang, "конфликты", "conflicts")} ${p.conflicts}$legacyHint",
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted
                    )
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = {
                        scope.launch(Dispatchers.IO) {
                            val raw = LierSyncService.runFolderCompareWithSaf(context, folder)
                            val preview = LierSyncNative.parsePreview(raw)
                            LierSyncState.addOrUpdateFolder(folder.copy(preview = preview))
                        }
                    }) {
                        Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Сравнить", "Compare"))
                    }
                    Button(
                        onClick = {
                            scope.launch(Dispatchers.IO) {
                                val res = LierSyncService.runFolderSyncWithSaf(context, folder)
                                val obj = runCatching { JSONObject(res) }.getOrNull()
                                val status = if (obj?.optBoolean("ok") == true) {
                                    "${tr(lang, "Синхронизировано", "Synced")} (${obj.optInt("chunks")} ${tr(lang, "бл.", "chunks")})"
                                } else {
                                    "${tr(lang, "Ошибка", "Error")}: ${obj?.optString("error") ?: res}"
                                }
                                LierSyncState.addOrUpdateFolder(folder.copy(status = status))
                            }
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                    ) {
                        Icon(LierIcons.Sync, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Синхр.", "Sync"))
                    }
                    IconButton(onClick = { LierSyncState.removeFolder(folder.id) }) {
                        Icon(LierIcons.Trash, contentDescription = tr(lang, "Удалить", "Delete"), tint = AccentRed, modifier = Modifier.size(18.dp))
                    }
                }
            }
        }
    }
}

@Composable
fun ClipboardScreen() {
    val context = LocalContext.current
    val autoClip by LierSyncState.autoClipboard.collectAsState()
    val targetAddr by LierSyncState.targetAddr.collectAsState()
    val history by LierSyncState.clipboardHistory.collectAsState()
    val lang by LierSyncState.language.collectAsState()
    var localPreview by remember {
        mutableStateOf(
            runCatching {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
            }.getOrDefault("")
        )
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item(key = "cb_controls", contentType = "cb_controls") {
            LierCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(tr(lang, "Автосинхронизация буфера (анти-эхо)", "Auto-sync clipboard (anti-echo)"), color = TextMain)
                    Switch(
                        checked = autoClip,
                        onCheckedChange = { LierSyncState.setAutoClipboard(it) },
                        colors = SwitchDefaults.colors(checkedTrackColor = AccentTeal, checkedThumbColor = BgBase)
                    )
                }
                Text(
                    tr(
                        lang,
                        "Используйте «Отправить буфер» и «Получить буфер» прямо из шторки уведомлений — заходить в приложение не нужно.",
                        "Use \"Send clipboard\" and \"Pull clipboard\" right from the notification shade without opening the app."
                    ),
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Button(
                        onClick = { LierSyncService.pushClipboardNow(context, targetAddr) },
                        modifier = Modifier.weight(1f),
                        colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                    ) {
                        Icon(LierIcons.ArrowUp, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Отправить", "Send"), fontWeight = FontWeight.SemiBold)
                    }
                    OutlinedButton(
                        onClick = { LierSyncService.pullClipboardAsync(context) },
                        modifier = Modifier.weight(1f),
                        border = TealBorder
                    ) {
                        Icon(LierIcons.ArrowDown, contentDescription = null, tint = AccentTeal, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Получить", "Pull"), color = AccentTeal, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        }
        item(key = "cb_local_preview", contentType = "cb_preview") {
            LierCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(tr(lang, "Текущий буфер телефона", "Current phone clipboard"), fontWeight = FontWeight.SemiBold, color = TextMain)
                    TextButton(onClick = {
                        localPreview = runCatching {
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                            cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString().orEmpty()
                        }.getOrDefault("")
                    }) {
                        Text(tr(lang, "Обновить", "Refresh"), color = AccentTeal)
                    }
                }
                Text(
                    if (localPreview.isNotBlank()) localPreview.take(240) else tr(lang, "Буфер пуст", "Clipboard is empty"),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (localPreview.isNotBlank()) TextMain else TextMuted
                )
            }
        }
        items(
            items = history,
            key = { "${it.time}_${it.direction}_${it.preview.hashCode()}" },
            contentType = { "cb_hist" }
        ) { rec ->
            LierCard {
                val isSent = rec.direction.contains("Отправ") || rec.direction.contains("Sent")
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.weight(1f)) {
                        Icon(
                            if (isSent) LierIcons.ArrowUp else LierIcons.ArrowDown,
                            contentDescription = null,
                            tint = if (isSent) AccentRed else AccentTeal,
                            modifier = Modifier.size(14.dp)
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            "${if (isSent) tr(lang, "Отправлено", "Sent") else tr(lang, "Получено", "Received")} · ${rec.time} · ${rec.peer}",
                            style = MaterialTheme.typography.labelSmall,
                            color = TextMuted
                        )
                    }
                    IconButton(onClick = { copyToPhoneClipboard(context, rec.preview, "LierSync Clipboard") }) {
                        Icon(LierIcons.Copy, contentDescription = tr(lang, "Копировать", "Copy"), tint = AccentTeal, modifier = Modifier.size(16.dp))
                    }
                }
                Text(rec.preview, style = MaterialTheme.typography.bodyMedium, color = TextMain)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ChannelsScreen() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val nodeInfo by LierSyncState.nodeInfo.collectAsState()
    val targetAddr by LierSyncState.targetAddr.collectAsState()
    val policy by LierSyncState.channelPolicy.collectAsState()
    val relay by LierSyncState.relayEndpoint.collectAsState()
    val channels by LierSyncState.channels.collectAsState()
    val btDevices by LierSyncState.btDevices.collectAsState()
    val selectedBtMac by LierSyncState.selectedBtMac.collectAsState()
    val pairingPin by LierSyncState.pairingPin.collectAsState()
    val lang by LierSyncState.language.collectAsState()
    var pingResult by remember { mutableStateOf("") }
    var qrStatus by remember { mutableStateOf("") }
    val myAddr = remember(nodeInfo, lang) { formatMyAddress(nodeInfo, lang) }
    var qrBitmap by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(myAddr, pairingPin) {
        qrBitmap = if (myAddr.contains(":")) {
            withContext(Dispatchers.Default) {
                val bytes = LierSyncNative.generatePairingQrPng(myAddr, pairingPin, 340)
                if (bytes.isNotEmpty()) BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap() else null
            }
        } else {
            null
        }
    }

    val qrScannerLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == Activity.RESULT_OK) {
            val raw = result.data?.getStringExtra(QrScannerActivity.EXTRA_QR_TEXT).orEmpty()
            if (raw.isNotBlank()) {
                val parsed = runCatching { JSONObject(LierSyncNative.parsePairingUriJson(raw)) }.getOrNull()
                if (parsed?.optBoolean("ok") == true) {
                    val scannedAddr = parsed.optString("addr")
                    val scannedPin = parsed.optString("pin")
                    if (scannedAddr.isNotBlank()) {
                        LierSyncState.setTargetAddr(scannedAddr)
                        qrStatus = "${tr(lang, "Сопряжение с", "Pairing with")} $scannedAddr..."
                        scope.launch(Dispatchers.IO) {
                            val res = LierSyncNative.pairWithPeerJson(scannedAddr, scannedPin)
                            val obj = runCatching { JSONObject(res) }.getOrNull()
                            if (obj?.optBoolean("ok") == true) {
                                val tp = org.larevole.liersync.nativebridge.TrustedPeerItem(
                                    deviceId = obj.optString("device_id"),
                                    deviceName = obj.optString("device_name"),
                                    fingerprint = obj.optString("fingerprint"),
                                    addedAt = obj.optString("added_at")
                                )
                                LierSyncState.addTrustedPeer(tp)
                                qrStatus = "${tr(lang, "Подключено по QR", "Paired via QR")}: ${tp.deviceName}"
                            } else {
                                qrStatus = "${tr(lang, "Адрес сохранён", "Address saved")}: $scannedAddr (${obj?.optString("error") ?: ""})"
                            }
                        }
                    }
                } else {
                    qrStatus = tr(lang, "Неизвестный QR-код", "Invalid QR code")
                }
            }
        }
    }

    val policies = remember(lang) {
        listOf(
            "Авто (Wi-Fi -> USB/Direct -> Bluetooth -> Relay)" to tr(lang, "Авто", "Auto"),
            "Только Wi-Fi / LAN" to "Wi-Fi / LAN",
            "Wi-Fi Direct / USB-модем" to "USB / Direct",
            "Bluetooth (резервный канал)" to "Bluetooth",
            "Удалённый Relay (Интернет)" to "Relay"
        )
    }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 4.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        item(key = "ch_diag", contentType = "ch_diag") {
            LierCard {
                Text(tr(lang, "Подключение и диагностика", "Connection & Diagnostics"), fontWeight = FontWeight.SemiBold, color = TextMain)
                Text("${tr(lang, "Мой адрес", "My address")}: $myAddr", style = MaterialTheme.typography.bodyMedium, color = AccentTeal)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { copyToPhoneClipboard(context, myAddr, "LierSync Address") }) {
                        Icon(LierIcons.Copy, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Копировать", "Copy"))
                    }
                    Button(
                        onClick = {
                            pingResult = "${tr(lang, "Проверка", "Checking")} $targetAddr..."
                            scope.launch(Dispatchers.IO) {
                                val raw = LierSyncNative.pingPeerJson(targetAddr)
                                val obj = runCatching { JSONObject(raw) }.getOrNull()
                                pingResult = if (obj?.optBoolean("ok") == true) {
                                    "OK: ${obj.optString("device_name")} (${obj.optString("os")}) · ${obj.optLong("latency_ms")} ${tr(lang, "мс", "ms")}"
                                } else {
                                    "${tr(lang, "Ошибка", "Error")}: ${obj?.optString("error") ?: raw}"
                                }
                            }
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                    ) {
                        Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text(tr(lang, "Проверить пир", "Ping peer"))
                    }
                }
                if (pingResult.isNotEmpty()) {
                    Text(pingResult, style = MaterialTheme.typography.bodySmall, color = AccentTeal)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = { qrScannerLauncher.launch(Intent(context, QrScannerActivity::class.java)) },
                        colors = ButtonDefaults.buttonColors(containerColor = AccentRed, contentColor = TextMain)
                    ) {
                        Text(tr(lang, "Сканировать QR", "Scan QR"))
                    }
                    OutlinedButton(onClick = {
                        context.startActivity(Intent(Settings.ACTION_WIFI_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    }) {
                        Icon(LierIcons.Channels, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Wi-Fi")
                    }
                    OutlinedButton(onClick = {
                        context.startActivity(Intent(Settings.ACTION_BLUETOOTH_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                    }) {
                        Icon(LierIcons.Bluetooth, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Bluetooth")
                    }
                }
                if (qrStatus.isNotEmpty()) {
                    Text(qrStatus, style = MaterialTheme.typography.bodySmall, color = AccentTeal)
                }
                val qrBmp = qrBitmap
                if (qrBmp != null) {
                    Spacer(Modifier.height(4.dp))
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Image(
                            bitmap = qrBmp,
                            contentDescription = "LierSync QR",
                            modifier = Modifier
                                .size(116.dp)
                                .clip(RoundedCornerShape(8.dp))
                                .background(Color.White)
                                .padding(4.dp)
                        )
                        Column {
                            Text(tr(lang, "QR этого телефона", "This phone's QR"), fontWeight = FontWeight.SemiBold, color = TextMain)
                            Text("PIN: $pairingPin", color = AccentTeal, fontWeight = FontWeight.Bold)
                            Text(myAddr, style = MaterialTheme.typography.labelSmall, color = TextMuted)
                        }
                    }
                }
            }
        }

        item(key = "ch_policy") {
            LierCard {
                Text(tr(lang, "Маршрутизация каналов", "Channel Routing"), fontWeight = FontWeight.SemiBold, color = TextMain)
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    policies.forEach { (fullName, shortLabel) ->
                        FilterChip(
                            selected = policy == fullName,
                            onClick = { LierSyncState.setChannelPolicy(fullName) },
                            label = { Text(shortLabel) },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = AccentTeal,
                                selectedLabelColor = BgBase
                            )
                        )
                    }
                }
                OutlinedTextField(
                    value = relay,
                    onValueChange = { LierSyncState.setRelayEndpoint(it) },
                    label = { Text(tr(lang, "Relay / Внешний IP", "Relay / External IP")) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
            }
        }

        item(key = "ch_bt") {
            LierCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("Bluetooth RFCOMM SPP", fontWeight = FontWeight.SemiBold, color = TextMain)
                    TextButton(onClick = { LierSyncState.setBtDevices(BluetoothSyncManager.listPairedDevices(context)) }) {
                        Text(tr(lang, "Обновить", "Refresh"), color = AccentTeal)
                    }
                }
                if (btDevices.isEmpty()) {
                    Text(
                        tr(
                            lang,
                            "Сопряжённых Bluetooth-устройств не найдено.",
                            "No paired Bluetooth devices found."
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted
                    )
                } else {
                    btDevices.forEach { dev ->
                        val selected = dev.mac == selectedBtMac
                        OutlinedButton(
                            onClick = { LierSyncState.selectBtMac(dev.mac) },
                            modifier = Modifier.fillMaxWidth(),
                            border = if (selected) TealBorder else CardBorder
                        ) {
                            Text(
                                "${dev.name} — ${dev.mac}",
                                color = if (selected) AccentTeal else TextMain
                            )
                        }
                    }
                    Button(
                        onClick = { LierSyncService.sendClipboardViaBluetooth(context, selectedBtMac) },
                        modifier = Modifier.fillMaxWidth(),
                        colors = ButtonDefaults.buttonColors(containerColor = AccentTeal, contentColor = BgBase)
                    ) {
                        Icon(LierIcons.Bluetooth, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(tr(lang, "Отправить буфер по Bluetooth", "Send clipboard via Bluetooth"))
                    }
                }
            }
        }

        items(channels, key = { it.medium }, contentType = { "ch_item" }) { ch ->
            LierCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            channelIcon(ch.medium),
                            contentDescription = null,
                            tint = if (ch.available) AccentTeal else TextMuted,
                            modifier = Modifier.size(18.dp)
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(ch.medium, fontWeight = FontWeight.Bold, color = TextMain)
                    }
                    Text(
                        if (ch.available) tr(lang, "Активен", "Active") else tr(lang, "Ожидание", "Standby"),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (ch.available) AccentTeal else TextMuted
                    )
                }
                Text(ch.endpointHint, style = MaterialTheme.typography.bodySmall, color = TextMuted)
                Text(ch.bandwidthNote, style = MaterialTheme.typography.bodySmall, color = TextMuted)
            }
        }
    }
}

private fun channelIcon(medium: String): ImageVector = when {
    medium.contains("Bluetooth", ignoreCase = true) -> LierIcons.Bluetooth
    medium.contains("Relay", ignoreCase = true) -> LierIcons.Globe
    else -> LierIcons.Channels
}

private fun openDownloadsFolder(context: Context) {
    val opened = runCatching {
        context.startActivity(
            Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        )
        true
    }.getOrDefault(false)
    if (!opened) {
        LierSyncState.addLog(
            tr(
                LierSyncState.language.value,
                "Откройте папку Download/LierSync в приложении «Файлы»",
                "Open Download/LierSync in your Files app"
            )
        )
    }
}

private fun openReceivedFile(context: Context, uriStr: String?, fileName: String) {
    if (uriStr.isNullOrBlank()) {
        openDownloadsFolder(context)
        return
    }
    val uri = Uri.parse(uriStr)
    val mime = context.contentResolver.getType(uri) ?: run {
        val ext = fileName.substringAfterLast('.', "").lowercase()
        android.webkit.MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
    }
    val intent = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, mime)
        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    runCatching {
        val title = "${tr(LierSyncState.language.value, "Открыть", "Open")} $fileName"
        context.startActivity(Intent.createChooser(intent, title).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }.onFailure {
        openDownloadsFolder(context)
    }
}

private fun copyUriToStaging(context: Context, uri: Uri): String? = runCatching {
    val name = context.contentResolver.query(uri, null, null, null, null)?.use { cursor ->
        val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
        if (cursor.moveToFirst() && idx >= 0) cursor.getString(idx) else null
    } ?: "file_${System.currentTimeMillis()}"

    val staging = File(context.cacheDir, "send_staging").apply { mkdirs() }
    val dest = File(staging, name)
    context.contentResolver.openInputStream(uri)?.use { input ->
        dest.outputStream().use { output -> input.copyTo(output) }
    }
    dest.absolutePath
}.getOrNull()
