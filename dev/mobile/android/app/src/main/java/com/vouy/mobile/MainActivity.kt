package com.vouy.mobile

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.GridView
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.Menu
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Extension
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import java.util.Calendar
import java.util.UUID

enum class MobileTab(val title: String, val icon: ImageVector) {
    Home("Home", Icons.Rounded.Home),
    Crew("Crew", Icons.Rounded.Group),
    More("More", Icons.Rounded.GridView)
}

data class MoreTile(
    val id: String,
    val title: String,
    val subtitle: String,
    val icon: ImageVector
)

class MainActivity : ComponentActivity() {
    private lateinit var client: VouyClient
    private var incomingDeepLink by mutableStateOf<String?>(null)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        client = VouyClient(this)
        incomingDeepLink = intent?.dataString

        setContent {
            VouyAppRoot(
                client = client,
                deepLinkPayload = incomingDeepLink,
                onConsumedDeepLink = { incomingDeepLink = null }
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        incomingDeepLink = intent.dataString
    }
}

@Composable
fun VouyAppRoot(
    client: VouyClient,
    deepLinkPayload: String?,
    onConsumedDeepLink: () -> Unit
) {
    var preset by remember { mutableStateOf(client.loadPreset()) }
    var config by remember { mutableStateOf(client.loadConfig()) }
    var isConnected by remember { mutableStateOf(false) }
    var selectedTab by remember { mutableStateOf(MobileTab.Home) }
    var showPairing by remember { mutableStateOf(false) }
    var activeMoreSheet by remember { mutableStateOf<String?>(null) }

    val projects = remember { mutableStateListOf<RemoteProject>() }
    var activeProjectPath by remember { mutableStateOf("") }

    val chats = remember {
        mutableStateListOf(
            ChatThreadSummary("welcome", "Desktop workspace check", "vouy", "Today")
        )
    }
    var activeChatId by remember { mutableStateOf("welcome") }
    val homeMessages = remember { mutableStateListOf<ChatMessage>() }
    val crewMessages = remember {
        mutableStateListOf(
            ChatMessage(
                id = "crew-intro",
                isUser = false,
                text = "Crew is linked to your desktop workspace. Coordinate across projects or ask for a review.",
                meta = "Crew"
            )
        )
    }

    val drawerState = rememberDrawerState(initialValue = DrawerValue.Closed)
    val scope = rememberCoroutineScope()

    if (deepLinkPayload != null) {
        client.parseQrPayload(deepLinkPayload)?.let { parsed ->
            val updated = ConnectionConfig(parsed.mode, parsed.url, parsed.token)
            config = updated
            scope.launch {
                val (saved, res) = client.connectAndVerify(updated)
                config = saved
                isConnected = res.isSuccess
                res.getOrNull()?.let { loaded ->
                    projects.clear()
                    projects.addAll(loaded)
                }
            }
        }
        onConsumedDeepLink()
    }

    VouyTheme(preset = preset) {
        val palette = LocalVouyPalette.current

        ModalNavigationDrawer(
            drawerState = drawerState,
            drawerContent = {
                ModalDrawerSheet(
                    drawerContainerColor = palette.canvas,
                    drawerTonalElevation = 0.dp
                ) {
                    ChatsDrawerContent(
                        palette = palette,
                        selectedTab = selectedTab,
                        chats = chats,
                        activeChatId = activeChatId,
                        onSelectTab = { tab ->
                            selectedTab = tab
                            scope.launch { drawerState.close() }
                        },
                        onSelectChat = { chat ->
                            activeChatId = chat.id
                            selectedTab = MobileTab.Home
                            scope.launch { drawerState.close() }
                        },
                        onNewChat = {
                            val id = "chat-${System.currentTimeMillis()}"
                            chats.add(0, ChatThreadSummary(id, "New chat", "vouy", "Now"))
                            activeChatId = id
                            homeMessages.clear()
                            selectedTab = MobileTab.Home
                            scope.launch { drawerState.close() }
                        },
                        onOpenSettings = {
                            scope.launch { drawerState.close() }
                            selectedTab = MobileTab.More
                            activeMoreSheet = "settings"
                        }
                    )
                }
            }
        ) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(palette.canvas)
            ) {
                when (selectedTab) {
                    MobileTab.Home -> HomeScreen(
                        palette = palette,
                        config = config,
                        isConnected = isConnected,
                        messages = homeMessages,
                        onOpenDrawer = { scope.launch { drawerState.open() } },
                        onOpenVoice = { activeMoreSheet = "voice" },
                        onOpenPairing = { showPairing = true },
                        onSendPrompt = { prompt ->
                            scope.launch {
                                homeMessages.add(ChatMessage(UUID.randomUUID().toString(), true, prompt))
                                val pendingId = UUID.randomUUID().toString()
                                homeMessages.add(ChatMessage(pendingId, false, "Thinking…", "Vouy", isPending = true))
                                val res = client.sendTask(config, prompt, activeProjectPath.ifEmpty { null })
                                val reply = res.getOrElse { it.message ?: "Could not reach desktop server." }
                                val idx = homeMessages.indexOfFirst { it.id == pendingId }
                                if (idx >= 0) {
                                    homeMessages[idx] = ChatMessage(pendingId, false, reply, "Vouy")
                                }
                            }
                        }
                    )

                    MobileTab.Crew -> CrewScreen(
                        palette = palette,
                        config = config,
                        messages = crewMessages,
                        onOpenDrawer = { scope.launch { drawerState.open() } },
                        onOpenVoice = { activeMoreSheet = "voice" },
                        onSendCrew = { prompt ->
                            scope.launch {
                                crewMessages.add(ChatMessage(UUID.randomUUID().toString(), true, prompt))
                                val pendingId = UUID.randomUUID().toString()
                                crewMessages.add(ChatMessage(pendingId, false, "Thinking…", "Crew", isPending = true))
                                val res = client.sendTask(config, "[Crew] $prompt", activeProjectPath.ifEmpty { null })
                                val reply = res.getOrElse { it.message ?: "Could not reach desktop server." }
                                val idx = crewMessages.indexOfFirst { it.id == pendingId }
                                if (idx >= 0) {
                                    crewMessages[idx] = ChatMessage(pendingId, false, reply, "Crew")
                                }
                            }
                        }
                    )

                    MobileTab.More -> MoreGridScreen(
                        palette = palette,
                        config = config,
                        preset = preset,
                        projectCount = projects.size,
                        onOpenDrawer = { scope.launch { drawerState.open() } },
                        onTileClick = { id ->
                            when (id) {
                                "crew" -> selectedTab = MobileTab.Crew
                                "connect" -> showPairing = true
                                else -> activeMoreSheet = id
                            }
                        }
                    )
                }

                FloatingTabBar(
                    palette = palette,
                    selectedTab = selectedTab,
                    onSelectTab = { selectedTab = it },
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .navigationBarsPadding()
                        .padding(horizontal = 28.dp, vertical = 12.dp)
                )

                if (showPairing) {
                    PairingOverlay(
                        palette = palette,
                        client = client,
                        initialConfig = config,
                        onDismiss = { showPairing = false },
                        onConnected = { saved, loadedProjects ->
                            config = saved
                            isConnected = true
                            projects.clear()
                            projects.addAll(loadedProjects)
                            if (activeProjectPath.isEmpty() && loadedProjects.isNotEmpty()) {
                                activeProjectPath = loadedProjects.first().path
                            }
                            showPairing = false
                        },
                        onDisconnect = {
                            client.clearConfig()
                            config = ConnectionConfig()
                            isConnected = false
                            projects.clear()
                            showPairing = false
                        }
                    )
                }

                activeMoreSheet?.let { sheetId ->
                    MoreDetailOverlay(
                        sheetId = sheetId,
                        palette = palette,
                        preset = preset,
                        config = config,
                        projects = projects,
                        activeProjectPath = activeProjectPath,
                        onSelectPreset = {
                            preset = it
                            client.savePreset(it)
                        },
                        onSelectProject = {
                            activeProjectPath = it
                            activeMoreSheet = null
                        },
                        onOpenConnect = {
                            activeMoreSheet = null
                            showPairing = true
                        },
                        onDismiss = { activeMoreSheet = null }
                    )
                }
            }
        }
    }
}

@Composable
private fun HomeScreen(
    palette: VouyPalette,
    config: ConnectionConfig,
    isConnected: Boolean,
    messages: List<ChatMessage>,
    onOpenDrawer: () -> Unit,
    onOpenVoice: () -> Unit,
    onOpenPairing: () -> Unit,
    onSendPrompt: (String) -> Unit
) {
    var draft by remember { mutableStateOf("") }
    val greeting = remember {
        when (Calendar.getInstance().get(Calendar.HOUR_OF_DAY)) {
            in 5..11 -> "Good morning"
            in 12..16 -> "Good afternoon"
            else -> "Good evening"
        }
    }

    Box(modifier = Modifier.fillMaxSize()) {
        AnimatedSkyWash(palette = palette)

        Column(
            modifier = Modifier
                .fillMaxSize()
                .statusBarsPadding()
                .navigationBarsPadding()
                .imePadding()
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Surface(
                    onClick = onOpenDrawer,
                    shape = CircleShape,
                    color = palette.surface.copy(alpha = 0.88f),
                    shadowElevation = 0.dp,
                    tonalElevation = 0.dp
                ) {
                    Box(modifier = Modifier.size(width = 44.dp, height = 38.dp), contentAlignment = Alignment.Center) {
                        Icon(Icons.Rounded.Menu, contentDescription = "Open Chats", tint = palette.text, modifier = Modifier.size(18.dp))
                    }
                }

                Surface(
                    onClick = onOpenVoice,
                    shape = CircleShape,
                    color = palette.surface.copy(alpha = 0.88f),
                    shadowElevation = 0.dp,
                    tonalElevation = 0.dp
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(Icons.Rounded.GraphicEq, contentDescription = "Voice", tint = palette.text, modifier = Modifier.size(16.dp))
                        Text("Voice", color = palette.text, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                    }
                }
            }

            if (messages.isEmpty()) {
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    verticalArrangement = Arrangement.Center
                ) {
                    Text(
                        text = greeting,
                        color = palette.text,
                        fontSize = 32.sp,
                        fontWeight = FontWeight.SemiBold,
                        letterSpacing = (-0.6).sp
                    )
                    Spacer(Modifier.height(6.dp))
                    Text(
                        text = if (config.isConfigured) "${config.mode.title}${if (isConnected) " · Connected" else ""}" else "Ready when you are",
                        color = palette.muted,
                        fontSize = 15.sp
                    )
                    Spacer(Modifier.height(22.dp))
                    Surface(
                        onClick = {
                            if (config.isConfigured) onSendPrompt("Check current desktop workspace status")
                            else onOpenPairing()
                        },
                        shape = RoundedCornerShape(18.dp),
                        color = palette.surface.copy(alpha = 0.88f),
                        shadowElevation = 0.dp,
                        tonalElevation = 0.dp
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(18.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = if (config.isConfigured) "Check desktop workspace" else "Pair with Vouy Desktop",
                                    color = palette.text,
                                    fontSize = 15.sp,
                                    fontWeight = FontWeight.SemiBold
                                )
                                Spacer(Modifier.height(3.dp))
                                Text(
                                    text = if (config.isConfigured) "Ask across your remote projects and tools" else "Scan a QR code or enter a Local, Tunnel, or Hosted URL",
                                    color = palette.muted,
                                    fontSize = 13.sp
                                )
                            }
                            Icon(Icons.AutoMirrored.Rounded.ArrowForward, contentDescription = null, tint = palette.muted, modifier = Modifier.size(18.dp))
                        }
                    }
                }
            } else {
                LazyColumn(
                    modifier = Modifier.weight(1f),
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    items(messages, key = { it.id }) { msg ->
                        MessageBubble(msg, palette)
                    }
                }
            }

            PillComposer(
                palette = palette,
                value = draft,
                onValueChange = { draft = it },
                placeholder = "Ask anything",
                showLeadingPlus = true,
                onPlusClick = onOpenPairing,
                onMicClick = onOpenVoice,
                onSendClick = {
                    val trimmed = draft.trim()
                    if (trimmed.isNotEmpty()) {
                        draft = ""
                        onSendPrompt(trimmed)
                    }
                },
                modifier = Modifier
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 84.dp)
            )
        }
    }
}

@Composable
private fun CrewScreen(
    palette: VouyPalette,
    config: ConnectionConfig,
    messages: List<ChatMessage>,
    onOpenDrawer: () -> Unit,
    onOpenVoice: () -> Unit,
    onSendCrew: (String) -> Unit
) {
    var draft by remember { mutableStateOf("") }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Surface(
                onClick = onOpenDrawer,
                shape = CircleShape,
                color = palette.surface,
                shadowElevation = 0.dp,
                tonalElevation = 0.dp
            ) {
                Box(modifier = Modifier.size(width = 44.dp, height = 38.dp), contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Menu, contentDescription = "Open Drawer", tint = palette.text, modifier = Modifier.size(18.dp))
                }
            }
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text("Crew", color = palette.text, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
                Text(
                    if (config.isConfigured) config.mode.title else "Desktop team room",
                    color = palette.muted,
                    fontSize = 12.sp
                )
            }
            Surface(
                onClick = onOpenVoice,
                shape = CircleShape,
                color = palette.surface,
                shadowElevation = 0.dp,
                tonalElevation = 0.dp
            ) {
                Box(modifier = Modifier.size(38.dp), contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.GraphicEq, contentDescription = "Voice", tint = palette.text, modifier = Modifier.size(16.dp))
                }
            }
        }

        LazyColumn(
            modifier = Modifier.weight(1f),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            items(messages, key = { it.id }) { msg ->
                MessageBubble(msg, palette)
            }
        }

        PillComposer(
            palette = palette,
            value = draft,
            onValueChange = { draft = it },
            placeholder = "Message Crew",
            showLeadingPlus = false,
            onPlusClick = {},
            onMicClick = onOpenVoice,
            onSendClick = {
                val trimmed = draft.trim()
                if (trimmed.isNotEmpty()) {
                    draft = ""
                    onSendCrew(trimmed)
                }
            },
            modifier = Modifier
                .padding(horizontal = 16.dp)
                .padding(bottom = 84.dp)
        )
    }
}

@Composable
private fun MoreGridScreen(
    palette: VouyPalette,
    config: ConnectionConfig,
    preset: VouyPreset,
    projectCount: Int,
    onOpenDrawer: () -> Unit,
    onTileClick: (String) -> Unit
) {
    var search by remember { mutableStateOf("") }
    val tiles = remember(config, preset, projectCount) {
        listOf(
            MoreTile("projects", "Projects", if (projectCount > 0) "$projectCount synced" else "Remote repos", Icons.Rounded.Folder),
            MoreTile("crew", "Crew", "Team room", Icons.Rounded.Group),
            MoreTile("scheduled", "Scheduled", "Tides & tasks", Icons.Rounded.Schedule),
            MoreTile("extensions", "Extensions", "Desktop tools", Icons.Rounded.Extension),
            MoreTile("voice", "Voice", "Hands-free", Icons.Rounded.GraphicEq),
            MoreTile("customize", "Customize", preset.label, Icons.Rounded.Palette),
            MoreTile("connect", "Connect", if (config.isConfigured) config.mode.title else "QR & server", Icons.Rounded.QrCodeScanner),
            MoreTile("settings", "Settings", "Host & prefs", Icons.Rounded.Settings)
        )
    }

    val filtered = tiles.filter {
        val q = search.trim().lowercase()
        q.isEmpty() || it.title.lowercase().contains(q) || it.subtitle.lowercase().contains(q)
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Surface(
                onClick = onOpenDrawer,
                shape = CircleShape,
                color = palette.surface,
                shadowElevation = 0.dp,
                tonalElevation = 0.dp
            ) {
                Box(modifier = Modifier.size(width = 44.dp, height = 38.dp), contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Menu, contentDescription = "Open Drawer", tint = palette.text, modifier = Modifier.size(18.dp))
                }
            }
            Spacer(Modifier.width(12.dp))
            Text("More", color = palette.text, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        }

        LazyVerticalGrid(
            columns = GridCells.Fixed(2),
            modifier = Modifier.weight(1f),
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            items(filtered, key = { it.id }) { tile ->
                Surface(
                    onClick = { onTileClick(tile.id) },
                    shape = RoundedCornerShape(20.dp),
                    color = palette.surface,
                    shadowElevation = 0.dp,
                    tonalElevation = 0.dp
                ) {
                    Column(modifier = Modifier.padding(16.dp)) {
                        Box(
                            modifier = Modifier
                                .size(38.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .background(palette.field),
                            contentAlignment = Alignment.Center
                        ) {
                            Icon(tile.icon, contentDescription = tile.title, tint = palette.text, modifier = Modifier.size(20.dp))
                        }
                        Spacer(Modifier.height(14.dp))
                        Text(tile.title, color = palette.text, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        Spacer(Modifier.height(2.dp))
                        Text(tile.subtitle, color = palette.muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }

        Surface(
            shape = CircleShape,
            color = palette.composer,
            shadowElevation = 0.dp,
            tonalElevation = 0.dp,
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp)
                .padding(bottom = 84.dp)
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 13.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Icon(Icons.Rounded.Search, contentDescription = null, tint = palette.muted, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(10.dp))
                Box(modifier = Modifier.weight(1f)) {
                    if (search.isEmpty()) Text("Search", color = palette.muted, fontSize = 15.sp)
                    BasicTextField(
                        value = search,
                        onValueChange = { search = it },
                        singleLine = true,
                        textStyle = TextStyle(color = palette.text, fontSize = 15.sp),
                        cursorBrush = SolidColor(palette.accent),
                        modifier = Modifier.fillMaxWidth()
                    )
                }
            }
        }
    }
}

@Composable
private fun ChatsDrawerContent(
    palette: VouyPalette,
    selectedTab: MobileTab,
    chats: List<ChatThreadSummary>,
    activeChatId: String,
    onSelectTab: (MobileTab) -> Unit,
    onSelectChat: (ChatThreadSummary) -> Unit,
    onNewChat: () -> Unit,
    onOpenSettings: () -> Unit
) {
    var searching by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }

    Column(
        modifier = Modifier
            .fillMaxHeight()
            .width(300.dp)
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(14.dp)
    ) {
        MobileTab.entries.forEach { tab ->
            val active = selectedTab == tab
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (active) palette.selected else Color.Transparent)
                    .clickable { onSelectTab(tab) }
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Icon(tab.icon, contentDescription = null, tint = palette.text, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(12.dp))
                Text(tab.title, color = palette.text, fontSize = 15.sp, fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium)
            }
        }

        Spacer(Modifier.height(14.dp))
        Text("Chats", color = palette.muted, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(horizontal = 12.dp))
        Spacer(Modifier.height(8.dp))

        if (searching) {
            Surface(shape = CircleShape, color = palette.field, modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp)) {
                Box(modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
                    if (query.isEmpty()) Text("Search chats", color = palette.muted, fontSize = 14.sp)
                    BasicTextField(
                        value = query,
                        onValueChange = { query = it },
                        singleLine = true,
                        textStyle = TextStyle(color = palette.text, fontSize = 14.sp),
                        cursorBrush = SolidColor(palette.accent),
                        modifier = Modifier.fillMaxWidth()
                    )
                }
            }
        }

        val visibleChats = chats.filter { query.isBlank() || it.title.contains(query, ignoreCase = true) }
        LazyColumn(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            items(visibleChats, key = { it.id }) { chat ->
                val active = chat.id == activeChatId && selectedTab == MobileTab.Home
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(if (active) palette.selected else Color.Transparent)
                        .clickable { onSelectChat(chat) }
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(chat.title, color = palette.text, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(chat.projectName, color = palette.muted, fontSize = 12.sp)
                    }
                    Text(chat.updatedLabel, color = palette.faint, fontSize = 11.sp)
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth().padding(top = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Surface(onClick = onNewChat, shape = CircleShape, color = palette.accent, shadowElevation = 0.dp) {
                Row(
                    modifier = Modifier.padding(horizontal = 18.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, tint = palette.onAccent, modifier = Modifier.size(16.dp))
                    Text("New", color = palette.onAccent, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                }
            }
            Spacer(Modifier.weight(1f))
            Surface(onClick = { searching = !searching; if (!searching) query = "" }, shape = CircleShape, color = palette.surface, shadowElevation = 0.dp) {
                Box(modifier = Modifier.size(40.dp), contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Search, contentDescription = "Search", tint = palette.soft, modifier = Modifier.size(18.dp))
                }
            }
            Surface(onClick = onOpenSettings, shape = CircleShape, color = palette.surface, shadowElevation = 0.dp) {
                Box(modifier = Modifier.size(40.dp), contentAlignment = Alignment.Center) {
                    Icon(Icons.Rounded.Settings, contentDescription = "Settings", tint = palette.soft, modifier = Modifier.size(18.dp))
                }
            }
        }
    }
}

@Composable
private fun FloatingTabBar(
    palette: VouyPalette,
    selectedTab: MobileTab,
    onSelectTab: (MobileTab) -> Unit,
    modifier: Modifier = Modifier
) {
    Surface(
        shape = CircleShape,
        color = palette.surface.copy(alpha = 0.94f),
        shadowElevation = 0.dp,
        tonalElevation = 0.dp,
        modifier = modifier
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(5.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            MobileTab.entries.forEach { tab ->
                val active = selectedTab == tab
                Surface(
                    onClick = { onSelectTab(tab) },
                    shape = CircleShape,
                    color = if (active) palette.accent else Color.Transparent,
                    shadowElevation = 0.dp,
                    tonalElevation = 0.dp,
                    modifier = Modifier.weight(1f)
                ) {
                    Row(
                        modifier = Modifier.padding(vertical = 10.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Icon(tab.icon, contentDescription = null, tint = if (active) palette.onAccent else palette.soft, modifier = Modifier.size(17.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(tab.title, color = if (active) palette.onAccent else palette.soft, fontSize = 14.sp, fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium)
                    }
                }
            }
        }
    }
}

@Composable
private fun PillComposer(
    palette: VouyPalette,
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    showLeadingPlus: Boolean,
    onPlusClick: () -> Unit,
    onMicClick: () -> Unit,
    onSendClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val canSend = value.trim().isNotEmpty()
    Surface(
        shape = RoundedCornerShape(28.dp),
        color = palette.composer,
        shadowElevation = 0.dp,
        tonalElevation = 0.dp,
        modifier = modifier.fillMaxWidth()
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (showLeadingPlus) {
                Surface(onClick = onPlusClick, shape = CircleShape, color = palette.field, shadowElevation = 0.dp) {
                    Box(modifier = Modifier.size(34.dp), contentAlignment = Alignment.Center) {
                        Icon(Icons.Rounded.Add, contentDescription = "Options", tint = palette.soft, modifier = Modifier.size(18.dp))
                    }
                }
                Spacer(Modifier.width(8.dp))
            }

            Box(
                modifier = Modifier
                    .weight(1f)
                    .padding(horizontal = if (showLeadingPlus) 2.dp else 8.dp)
            ) {
                if (value.isEmpty()) Text(placeholder, color = palette.muted, fontSize = 15.sp)
                BasicTextField(
                    value = value,
                    onValueChange = onValueChange,
                    maxLines = 4,
                    textStyle = TextStyle(color = palette.text, fontSize = 15.sp),
                    cursorBrush = SolidColor(palette.accent),
                    modifier = Modifier.fillMaxWidth()
                )
            }

            Surface(
                onClick = { if (canSend) onSendClick() else onMicClick() },
                shape = CircleShape,
                color = if (canSend) palette.accent else palette.field,
                shadowElevation = 0.dp
            ) {
                Box(modifier = Modifier.size(34.dp), contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = if (canSend) Icons.Rounded.ArrowUpward else Icons.Rounded.Mic,
                        contentDescription = if (canSend) "Send" else "Voice",
                        tint = if (canSend) palette.onAccent else palette.soft,
                        modifier = Modifier.size(17.dp)
                    )
                }
            }
        }
    }
}

@Composable
private fun MessageBubble(message: ChatMessage, palette: VouyPalette) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = if (message.isUser) Arrangement.End else Arrangement.Start
    ) {
        Surface(
            shape = RoundedCornerShape(20.dp),
            color = if (message.isUser) palette.accent else palette.bubble,
            shadowElevation = 0.dp,
            tonalElevation = 0.dp,
            modifier = Modifier.widthIn(max = 310.dp)
        ) {
            Column(modifier = Modifier.padding(horizontal = 15.dp, vertical = 12.dp)) {
                if (!message.isUser && message.meta.isNotEmpty()) {
                    Text(message.meta, color = palette.muted, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                    Spacer(Modifier.height(3.dp))
                }
                Text(
                    text = message.text,
                    color = when {
                        message.isUser -> palette.onAccent
                        message.isPending -> palette.muted
                        else -> palette.text
                    },
                    fontSize = 15.sp
                )
            }
        }
    }
}

@Composable
private fun PairingOverlay(
    palette: VouyPalette,
    client: VouyClient,
    initialConfig: ConnectionConfig,
    onDismiss: () -> Unit,
    onConnected: (ConnectionConfig, List<RemoteProject>) -> Unit,
    onDisconnect: () -> Unit
) {
    var mode by remember { mutableStateOf(initialConfig.mode) }
    var url by remember { mutableStateOf(initialConfig.serverUrl) }
    var token by remember { mutableStateOf(initialConfig.token) }
    var qrInput by remember { mutableStateOf("") }
    var showQrCameraPlaceholder by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(20.dp)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Column {
                    Text("Connect to Vouy", color = palette.text, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
                    Text("Local Network, Tunnel, Hosted, or QR Code", color = palette.muted, fontSize = 13.sp)
                }
                Surface(onClick = onDismiss, shape = CircleShape, color = palette.surface) {
                    Box(modifier = Modifier.size(36.dp), contentAlignment = Alignment.Center) {
                        Icon(Icons.Rounded.Close, contentDescription = "Close", tint = palette.soft, modifier = Modifier.size(18.dp))
                    }
                }
            }

            Surface(
                onClick = { showQrCameraPlaceholder = !showQrCameraPlaceholder },
                shape = RoundedCornerShape(18.dp),
                color = palette.surface,
                shadowElevation = 0.dp
            ) {
                Row(modifier = Modifier.fillMaxWidth().padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, tint = palette.text, modifier = Modifier.size(26.dp))
                    Spacer(Modifier.width(12.dp))
                    Column {
                        Text("QR Code Sign-In", color = palette.text, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                        Text("Camera placeholder or paste vouy://pair?... payload", color = palette.muted, fontSize = 12.sp)
                    }
                }
            }

            if (showQrCameraPlaceholder) {
                Surface(shape = RoundedCornerShape(18.dp), color = palette.surface) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("Camera viewfinder ready for CameraX/ML Kit binding. Paste QR payload below to pair immediately:", color = palette.muted, fontSize = 12.sp)
                        BorderlessField(palette, qrInput, { qrInput = it }, "vouy://pair?url=...&token=...")
                        Surface(
                            onClick = {
                                val parsed = client.parseQrPayload(qrInput)
                                if (parsed == null) {
                                    notice = "Invalid vouy://pair URL or JSON payload."
                                } else {
                                    mode = parsed.mode
                                    url = parsed.url
                                    token = parsed.token
                                    showQrCameraPlaceholder = false
                                    notice = "QR payload loaded. Tap Save & Connect."
                                }
                            },
                            shape = CircleShape,
                            color = palette.accent
                        ) {
                            Box(modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp), contentAlignment = Alignment.Center) {
                                Text("Apply QR Payload", color = palette.onAccent, fontWeight = FontWeight.SemiBold)
                            }
                        }
                    }
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                ConnectionMode.entries.forEach { m ->
                    val active = mode == m
                    Surface(
                        onClick = { mode = m },
                        shape = CircleShape,
                        color = if (active) palette.accent else palette.surface,
                        modifier = Modifier.weight(1f)
                    ) {
                        Box(modifier = Modifier.padding(vertical = 10.dp), contentAlignment = Alignment.Center) {
                            Text(m.title, color = if (active) palette.onAccent else palette.soft, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1)
                        }
                    }
                }
            }

            BorderlessField(palette, url, { url = it }, mode.placeholder)
            BorderlessField(palette, token, { token = it }, "Bearer token or passkey", masked = true)

            if (notice.isNotEmpty()) {
                Surface(shape = RoundedCornerShape(14.dp), color = palette.surface) {
                    Text(notice, color = palette.soft, fontSize = 13.sp, modifier = Modifier.fillMaxWidth().padding(14.dp))
                }
            }

            Surface(
                onClick = {
                    if (busy) return@Surface
                    busy = true
                    notice = "Connecting…"
                    scope.launch {
                        val candidate = ConnectionConfig(mode, url, token)
                        val (saved, res) = client.connectAndVerify(candidate)
                        busy = false
                        res.fold(
                            onSuccess = { loaded -> onConnected(saved, loaded) },
                            onFailure = { err -> notice = err.message ?: "Connection failed." }
                        )
                    }
                },
                shape = CircleShape,
                color = palette.accent
            ) {
                Box(modifier = Modifier.fillMaxWidth().padding(vertical = 14.dp), contentAlignment = Alignment.Center) {
                    Text(if (busy) "Connecting…" else "Save & Connect", color = palette.onAccent, fontWeight = FontWeight.SemiBold)
                }
            }

            if (initialConfig.isConfigured) {
                Surface(onClick = onDisconnect, shape = CircleShape, color = palette.surface) {
                    Box(modifier = Modifier.fillMaxWidth().padding(vertical = 13.dp), contentAlignment = Alignment.Center) {
                        Text("Disconnect", color = palette.danger, fontWeight = FontWeight.Medium)
                    }
                }
            }
        }
    }
}

@Composable
private fun MoreDetailOverlay(
    sheetId: String,
    palette: VouyPalette,
    preset: VouyPreset,
    config: ConnectionConfig,
    projects: List<RemoteProject>,
    activeProjectPath: String,
    onSelectPreset: (VouyPreset) -> Unit,
    onSelectProject: (String) -> Unit,
    onOpenConnect: () -> Unit,
    onDismiss: () -> Unit
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.canvas)
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(20.dp)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Text(sheetId.replaceFirstChar { it.uppercase() }, color = palette.text, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
                Surface(onClick = onDismiss, shape = CircleShape, color = palette.surface) {
                    Box(modifier = Modifier.size(36.dp), contentAlignment = Alignment.Center) {
                        Icon(Icons.Rounded.Close, contentDescription = "Close", tint = palette.soft, modifier = Modifier.size(18.dp))
                    }
                }
            }

            when (sheetId) {
                "customize" -> VouyPreset.entries.forEach { p ->
                    val active = p == preset
                    Surface(
                        onClick = { onSelectPreset(p) },
                        shape = RoundedCornerShape(16.dp),
                        color = if (active) palette.selected else palette.surface
                    ) {
                        Row(modifier = Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                            Text(p.label, color = palette.text, fontWeight = FontWeight.Medium)
                            if (active) Text("Active", color = palette.muted, fontSize = 12.sp)
                        }
                    }
                }

                "projects" -> if (projects.isEmpty()) {
                    Surface(onClick = onOpenConnect, shape = RoundedCornerShape(16.dp), color = palette.surface) {
                        Text("Connect to your desktop server to load projects.", color = palette.muted, modifier = Modifier.fillMaxWidth().padding(16.dp))
                    }
                } else {
                    projects.forEach { proj ->
                        Surface(
                            onClick = { onSelectProject(proj.path) },
                            shape = RoundedCornerShape(16.dp),
                            color = if (proj.path == activeProjectPath) palette.selected else palette.surface
                        ) {
                            Column(modifier = Modifier.fillMaxWidth().padding(16.dp)) {
                                Text(proj.name, color = palette.text, fontWeight = FontWeight.SemiBold)
                                Text(proj.path, color = palette.muted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }

                else -> {
                    Surface(shape = RoundedCornerShape(16.dp), color = palette.surface) {
                        Text(
                            text = if (config.isConfigured) "Connected to ${config.normalizedUrl} (${config.mode.title})." else "Connect your desktop Vouy host to unlock remote ${sheetId}.",
                            color = palette.muted,
                            modifier = Modifier.fillMaxWidth().padding(16.dp)
                        )
                    }
                    Surface(onClick = onOpenConnect, shape = CircleShape, color = palette.accent) {
                        Box(modifier = Modifier.fillMaxWidth().padding(vertical = 14.dp), contentAlignment = Alignment.Center) {
                            Text("Manage Connection", color = palette.onAccent, fontWeight = FontWeight.SemiBold)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BorderlessField(
    palette: VouyPalette,
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    masked: Boolean = false
) {
    Surface(shape = RoundedCornerShape(16.dp), color = palette.field, shadowElevation = 0.dp) {
        Box(modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp)) {
            if (value.isEmpty()) Text(placeholder, color = palette.muted, fontSize = 14.sp)
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                singleLine = true,
                visualTransformation = if (masked) PasswordVisualTransformation() else VisualTransformation.None,
                textStyle = TextStyle(color = palette.text, fontSize = 14.sp),
                cursorBrush = SolidColor(palette.accent),
                modifier = Modifier.fillMaxWidth()
            )
        }
    }
}
