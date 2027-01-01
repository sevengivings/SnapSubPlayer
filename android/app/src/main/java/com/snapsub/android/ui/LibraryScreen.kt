package com.snapsub.android.ui

import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.FolderOpen
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Storage
import androidx.compose.material.icons.filled.Subtitles
import androidx.compose.material.icons.filled.SubtitlesOff
import androidx.compose.material.icons.filled.VideoLibrary
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.snapsub.android.data.LOCAL_SERVER_ID
import com.snapsub.android.data.NasProtocol
import com.snapsub.android.data.NasServer
import com.snapsub.android.data.RecentMedia
import com.snapsub.android.data.SubtitleCacheStore
import com.snapsub.android.local.LocalVideoEntry
import com.snapsub.android.local.LocalVideoStore
import com.snapsub.android.nas.NasEntry
import com.snapsub.android.nas.createNasClient
import com.snapsub.android.nas.parentNasPath
import com.snapsub.android.nativebridge.SrtExportResponse
import com.snapsub.android.ui.theme.AccentBlue
import com.snapsub.android.ui.theme.BgCard
import com.snapsub.android.ui.theme.BgPanel
import com.snapsub.android.ui.theme.ErrRed
import com.snapsub.android.ui.theme.OkGreen
import com.snapsub.android.ui.theme.TextMuted
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibraryScreen(
    servers: List<NasServer>,
    recents: List<RecentMedia>,
    isQuestDevice: Boolean = false,
    vrModeEnabled: Boolean = false,
    onToggleVrMode: () -> Unit = {},
    onAddServer: (NasServer) -> Unit,
    onUpdateServer: (NasServer) -> Unit,
    onDeleteServer: (String) -> Unit,
    onOpenSettings: () -> Unit,
    onPlayMedia: (server: NasServer, path: String, title: String) -> Unit,
    onPlayLocalMedia: (uriString: String, title: String) -> Unit,
    onDeleteRecent: (RecentMedia) -> Unit,
    onClearRecents: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var activeServer by remember { mutableStateOf<NasServer?>(null) }
    var currentPath by remember { mutableStateOf("") }
    var entries by remember { mutableStateOf<List<NasEntry>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var showAddDialog by remember { mutableStateOf(false) }
    var editingServer by remember { mutableStateOf<NasServer?>(null) }
    var showClearRecentsConfirm by remember { mutableStateOf(false) }
    var exportTargetKey by remember { mutableStateOf<String?>(null) }
    var exportTargetTitle by remember { mutableStateOf<String?>(null) }
    var exportSnapshot by remember { mutableStateOf<SrtExportResponse?>(null) }
    var exportNotice by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    var cacheVersion by remember { mutableStateOf(0) }
    var pendingDeleteCache by remember { mutableStateOf<Triple<String, String, String>?>(null) }

    val saveSrtPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.CreateDocument("application/x-subrip")
    ) { uri ->
        val snap = exportSnapshot ?: return@rememberLauncherForActivityResult
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val content = snap.translatedSrt.ifBlank { snap.originalSrt }
            val res = withContext(Dispatchers.IO) {
                runCatching {
                    context.contentResolver.openOutputStream(uri)?.use { out ->
                        out.write(content.toByteArray(Charsets.UTF_8))
                        out.flush()
                    } ?: error("파일 쓰기 스트림을 열지 못했습니다.")
                }
            }
            exportNotice = res.fold(
                onSuccess = { "선택한 위치에 SRT 저장 완료 (${snap.totalCues}줄)" to false },
                onFailure = { "저장 실패: ${it.message}" to true },
            )
        }
    }

    LaunchedEffect(exportNotice) {
        if (exportNotice != null) {
            delay(4000L)
            exportNotice = null
        }
    }

    val visibleRecents = remember(recents, servers) {
        recents.filter { it.serverId == LOCAL_SERVER_ID || servers.any { s -> s.id == it.serverId } }
    }

    var browsingLocalVideos by remember { mutableStateOf(false) }
    var localVideos by remember { mutableStateOf<List<LocalVideoEntry>>(emptyList()) }
    var localLoading by remember { mutableStateOf(false) }
    var localPermissionDenied by remember { mutableStateOf(false) }
    var localReloadTick by remember { mutableStateOf(0) }

    BackHandler(enabled = browsingLocalVideos || activeServer != null) {
        if (browsingLocalVideos) {
            browsingLocalVideos = false
        } else if (activeServer != null) {
            val parent = parentNasPath(currentPath)
            if (parent == null) {
                activeServer = null
                currentPath = ""
            } else {
                currentPath = parent
            }
        }
    }

    val openVideoPicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION,
                )
            }
            val title = LocalVideoStore.resolveDisplayName(context, uri)
            onPlayLocalMedia(uri.toString(), title)
        }
    }

    val permissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission()
    ) { _ ->
        val granted = LocalVideoStore.hasReadPermission(context)
        localPermissionDenied = !granted
        browsingLocalVideos = true
        if (granted) {
            localReloadTick++
        }
    }

    LaunchedEffect(browsingLocalVideos, localReloadTick) {
        if (!browsingLocalVideos) return@LaunchedEffect
        if (!LocalVideoStore.hasReadPermission(context)) {
            localPermissionDenied = true
            localVideos = emptyList()
            localLoading = false
            return@LaunchedEffect
        }
        localPermissionDenied = false
        localLoading = true
        localVideos = runCatching { LocalVideoStore.listDeviceVideos(context) }
            .getOrDefault(emptyList())
        localLoading = false
    }

    LaunchedEffect(activeServer?.id, currentPath) {
        val srv = activeServer ?: return@LaunchedEffect
        loading = true
        errorMsg = null
        val res = withContext(Dispatchers.IO) {
            runCatching {
                createNasClient(srv).use { client ->
                    client.listDirectory(currentPath)
                }
            }
        }
        res.onSuccess { list ->
            entries = list
        }.onFailure { err ->
            errorMsg = err.message ?: err.toString()
            entries = emptyList()
        }
        loading = false
    }

    Scaffold(
        containerColor = BgPanel,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = BgPanel),
                title = {
                    val srv = activeServer
                    when {
                        browsingLocalVideos -> {
                            Column {
                                Text("기기 내 비디오", maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    text = "${localVideos.size}개",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = TextMuted,
                                )
                            }
                        }
                        srv == null -> {
                            Text("SnapSubPlayer")
                        }
                        else -> {
                            Column {
                                Text(srv.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(
                                    text = if (currentPath.isEmpty()) "/" else "/$currentPath",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = TextMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                },
                navigationIcon = {
                    if (browsingLocalVideos) {
                        IconButton(onClick = { browsingLocalVideos = false }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "뒤로")
                        }
                    } else if (activeServer != null) {
                        IconButton(onClick = {
                            val parent = parentNasPath(currentPath)
                            if (parent == null) {
                                activeServer = null
                                currentPath = ""
                            } else {
                                currentPath = parent
                            }
                        }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "상위 폴더")
                        }
                    }
                },
                actions = {
                    if (isQuestDevice) {
                        FilterChip(
                            selected = vrModeEnabled,
                            onClick = onToggleVrMode,
                            label = { Text("VR 모드", maxLines = 1) },
                            modifier = Modifier.padding(end = 4.dp),
                        )
                    }
                    if (browsingLocalVideos) {
                        IconButton(onClick = { localReloadTick++ }) {
                            Icon(Icons.Filled.Refresh, contentDescription = "새로고침")
                        }
                    }
                    IconButton(onClick = onOpenSettings) {
                        Icon(Icons.Filled.Settings, contentDescription = "설정")
                    }
                }
            )
        },
        floatingActionButton = {
            if (activeServer == null && !browsingLocalVideos) {
                FloatingActionButton(
                    onClick = { showAddDialog = true },
                    containerColor = AccentBlue,
                ) {
                    Icon(Icons.Filled.Add, contentDescription = "NAS 서버 추가")
                }
            }
        }
    ) { padding ->
        val srv = activeServer
        if (browsingLocalVideos) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(padding)
            ) {
                when {
                    localLoading -> CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))
                    localPermissionDenied -> {
                        Column(
                            modifier = Modifier
                                .align(Alignment.Center)
                                .padding(24.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text("비디오 접근 권한이 필요합니다", style = MaterialTheme.typography.titleMedium)
                            Text(
                                "기기 내 비디오 목록을 불러오려면 권한을 허용하거나, 아래 버튼으로 권한 없이 파일을 직접 선택하세요.",
                                color = TextMuted,
                            )
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                Button(onClick = {
                                    permissionLauncher.launch(LocalVideoStore.requiredReadPermission())
                                }) {
                                    Text("권한 요청")
                                }
                                TextButton(onClick = { openVideoPicker.launch(arrayOf("video/*")) }) {
                                    Text("파일 직접 선택")
                                }
                            }
                        }
                    }
                    localVideos.isEmpty() -> {
                        Column(
                            modifier = Modifier
                                .align(Alignment.Center)
                                .padding(24.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text("표시할 기기 비디오가 없습니다.", color = TextMuted)
                            Button(onClick = { openVideoPicker.launch(arrayOf("video/*")) }) {
                                Text("파일 직접 선택")
                            }
                        }
                    }
                    else -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(horizontal = 16.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(localVideos, key = { it.id }) { video ->
                                Card(
                                    colors = CardDefaults.cardColors(containerColor = BgCard),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable { onPlayLocalMedia(video.uriString, video.name) }
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(14.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Icon(Icons.Filled.Movie, contentDescription = null, tint = OkGreen)
                                        Spacer(Modifier.width(12.dp))
                                        Column(modifier = Modifier.weight(1f)) {
                                            Text(
                                                video.name,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            val mb = video.sizeBytes / (1024.0 * 1024.0)
                                            val sizeLabel = if (mb >= 1024.0) {
                                                "%.2f GiB".format(mb / 1024.0)
                                            } else {
                                                "%.1f MiB".format(mb)
                                            }
                                            val meta = buildString {
                                                append(video.folder)
                                                if (video.durationMs > 0L) {
                                                    append(" · ")
                                                    append(LocalVideoStore.formatDuration(video.durationMs))
                                                }
                                                append(" · ")
                                                append(sizeLabel)
                                            }
                                            Text(meta, style = MaterialTheme.typography.bodySmall, color = TextMuted)
                                        }
                                    }
                                }
                            }
                            item { Spacer(Modifier.height(24.dp)) }
                        }
                    }
                }
            }
        } else if (srv == null) {
            LazyColumn(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(padding)
                    .padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                item {
                    Text(
                        "기기 내 비디오",
                        style = MaterialTheme.typography.titleMedium,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
                item {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Card(
                            colors = CardDefaults.cardColors(containerColor = BgCard),
                            modifier = Modifier
                                .weight(1f)
                                .clickable {
                                    if (LocalVideoStore.hasReadPermission(context)) {
                                        localPermissionDenied = false
                                        browsingLocalVideos = true
                                        localReloadTick++
                                    } else {
                                        permissionLauncher.launch(LocalVideoStore.requiredReadPermission())
                                    }
                                }
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(Icons.Filled.VideoLibrary, contentDescription = null, tint = OkGreen)
                                Spacer(Modifier.width(10.dp))
                                Column {
                                    Text("기기 비디오 목록", style = MaterialTheme.typography.titleSmall)
                                    Text(
                                        "갤러리/폴더 검색",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = TextMuted,
                                    )
                                }
                            }
                        }
                        Card(
                            colors = CardDefaults.cardColors(containerColor = BgCard),
                            modifier = Modifier
                                .weight(1f)
                                .clickable { openVideoPicker.launch(arrayOf("video/*")) }
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(Icons.Filled.FolderOpen, contentDescription = null, tint = AccentBlue)
                                Spacer(Modifier.width(10.dp))
                                Column {
                                    Text("파일 직접 선택", style = MaterialTheme.typography.titleSmall)
                                    Text(
                                        "권한 없이 열기",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = TextMuted,
                                    )
                                }
                            }
                        }
                    }
                }
                item {
                    Text(
                        "NAS / 공유 폴더 (LAN · Tailscale)",
                        style = MaterialTheme.typography.titleMedium,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
                if (servers.isEmpty()) {
                    item {
                        Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                            Column(modifier = Modifier.padding(16.dp)) {
                                Text("등록된 NAS / 공유 폴더가 없습니다.")
                                Spacer(Modifier.height(4.dp))
                                Text(
                                    "오른쪽 아래 + 버튼으로 SMB2/3 또는 WebDAV 서버를 추가하세요. Tailscale IP(100.x.y.z)도 그대로 사용할 수 있습니다.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = TextMuted,
                                )
                            }
                        }
                    }
                } else {
                    items(servers, key = { it.id }) { server ->
                        Card(
                            colors = CardDefaults.cardColors(containerColor = BgCard),
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    activeServer = server
                                    currentPath = ""
                                }
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(Icons.Filled.Storage, contentDescription = null, tint = AccentBlue)
                                Spacer(Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(server.name, style = MaterialTheme.typography.titleSmall)
                                    val detail = buildString {
                                        append(server.protocol.name)
                                        append(" · ")
                                        append(server.host)
                                        if (server.share.isNotBlank()) {
                                            append("/")
                                            append(server.share)
                                        }
                                    }
                                    Text(detail, style = MaterialTheme.typography.bodySmall, color = TextMuted)
                                }
                                IconButton(onClick = { editingServer = server }) {
                                    Icon(Icons.Filled.Edit, contentDescription = "편집", tint = TextMuted)
                                }
                                IconButton(onClick = { onDeleteServer(server.id) }) {
                                    Icon(Icons.Filled.Delete, contentDescription = "삭제", tint = TextMuted)
                                }
                            }
                        }
                    }
                }

                if (exportNotice != null) {
                    val (msg, isErr) = exportNotice!!
                    item {
                        Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                            Text(
                                text = msg,
                                color = if (isErr) ErrRed else OkGreen,
                                style = MaterialTheme.typography.bodySmall,
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                            )
                        }
                    }
                }
                if (visibleRecents.isNotEmpty()) {
                    item {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(top = 12.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                "최근 재생",
                                style = MaterialTheme.typography.titleMedium,
                            )
                            TextButton(onClick = { showClearRecentsConfirm = true }) {
                                Text("전체 지우기", color = TextMuted)
                            }
                        }
                    }
                    items(visibleRecents, key = { "${it.serverId}|${it.path}" }) { item ->
                        val targetKey = if (item.serverId == LOCAL_SERVER_ID) {
                            "local:${item.path}"
                        } else {
                            "nas:${item.serverId}:${item.path}"
                        }
                        val hasCachedSrt = remember(targetKey, recents, cacheVersion) {
                            SubtitleCacheStore.hasCache(context, targetKey)
                        }
                        val onExportClick: () -> Unit = {
                            val snap = SubtitleCacheStore.loadAsExport(context, targetKey)
                            if (snap != null) {
                                exportTargetKey = targetKey
                                exportTargetTitle = item.title
                                exportSnapshot = snap
                            } else {
                                exportNotice = "저장된 캐시 자막이 없습니다." to true
                            }
                        }
                        val onDeleteCacheClick: () -> Unit = {
                            val snap = SubtitleCacheStore.loadAsExport(context, targetKey)
                            val detail = if (snap != null) {
                                "인식 언어: ${snap.sourceLang} · 총 ${snap.totalCues}줄 (번역 ${snap.translatedCues}줄)"
                            } else {
                                "저장된 자막 캐시"
                            }
                            pendingDeleteCache = Triple(targetKey, item.title, detail)
                        }
                        if (item.serverId == LOCAL_SERVER_ID) {
                            RecentMediaCard(
                                item = item,
                                hasCachedSrt = hasCachedSrt,
                                onExportSrt = onExportClick,
                                onDeleteCache = onDeleteCacheClick,
                                onClick = { onPlayLocalMedia(item.path, item.title) },
                                onDelete = { onDeleteRecent(item) },
                            )
                        } else {
                            val matchServer = servers.find { it.id == item.serverId }
                            if (matchServer != null) {
                                RecentMediaCard(
                                    item = item,
                                    hasCachedSrt = hasCachedSrt,
                                    onExportSrt = onExportClick,
                                    onDeleteCache = onDeleteCacheClick,
                                    onClick = { onPlayMedia(matchServer, item.path, item.title) },
                                    onDelete = { onDeleteRecent(item) },
                                )
                            }
                        }
                    }
                }
                item { Spacer(Modifier.height(72.dp)) }
            }
        } else {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(padding)
            ) {
                when {
                    loading -> CircularProgressIndicator(modifier = Modifier.align(Alignment.Center))
                    errorMsg != null -> {
                        Column(
                            modifier = Modifier
                                .align(Alignment.Center)
                                .padding(24.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Text("연결 실패", color = ErrRed, style = MaterialTheme.typography.titleMedium)
                            Spacer(Modifier.height(6.dp))
                            Text(errorMsg.orEmpty(), color = TextMuted)
                            Spacer(Modifier.height(12.dp))
                            Button(onClick = {
                                val reload = currentPath
                                currentPath = "$reload "
                                currentPath = reload
                            }) {
                                Text("다시 시도")
                            }
                        }
                    }
                    entries.isEmpty() -> {
                        Text(
                            "표시할 폴더 또는 영상 파일이 없습니다.",
                            color = TextMuted,
                            modifier = Modifier.align(Alignment.Center),
                        )
                    }
                    else -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(horizontal = 16.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(entries, key = { it.path }) { entry ->
                                Card(
                                    colors = CardDefaults.cardColors(containerColor = BgCard),
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .clickable {
                                            if (entry.isDirectory) {
                                                currentPath = entry.path
                                            } else {
                                                onPlayMedia(srv, entry.path, entry.name)
                                            }
                                        }
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(14.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                    ) {
                                        Icon(
                                            imageVector = if (entry.isDirectory) Icons.Filled.Folder else Icons.Filled.Movie,
                                            contentDescription = null,
                                            tint = if (entry.isDirectory) AccentBlue else OkGreen,
                                        )
                                        Spacer(Modifier.width(12.dp))
                                        Column(modifier = Modifier.weight(1f)) {
                                            Text(
                                                entry.name,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            if (!entry.isDirectory) {
                                                val mb = entry.sizeBytes / (1024.0 * 1024.0)
                                                Text(
                                                    text = if (mb >= 1024.0) {
                                                        "%.2f GiB".format(mb / 1024.0)
                                                    } else {
                                                        "%.1f MiB".format(mb)
                                                    },
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = TextMuted,
                                                )
                                            }
                                        }
                                        if (entry.hasTranslatedSrt || entry.hasOriginalSrt) {
                                            Spacer(Modifier.width(8.dp))
                                            Icon(
                                                Icons.Filled.Subtitles,
                                                contentDescription = "SRT 있음",
                                                tint = if (entry.hasTranslatedSrt) OkGreen else TextMuted,
                                            )
                                        }
                                    }
                                }
                            }
                            item { Spacer(Modifier.height(24.dp)) }
                        }
                    }
                }
            }
        }
    }

    if (pendingDeleteCache != null) {
        val (keyToDelete, cacheTitle, cacheDetail) = pendingDeleteCache!!
        AlertDialog(
            onDismissRequest = { pendingDeleteCache = null },
            containerColor = BgCard,
            title = { Text("자막 캐시 삭제") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(cacheTitle, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text(cacheDetail, style = MaterialTheme.typography.bodySmall, color = TextMuted)
                    Text(
                        "이 영상의 저장된 자막 캐시만 삭제할까요? 다음 재생 시 새로 인식합니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                    )
                }
            },
            confirmButton = {
                Button(onClick = {
                    SubtitleCacheStore.delete(context, keyToDelete)
                    cacheVersion++
                    pendingDeleteCache = null
                    exportNotice = "이 영상의 캐시 자막을 삭제했습니다." to false
                }) {
                    Text("삭제")
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDeleteCache = null }) {
                    Text("취소")
                }
            },
        )
    }

    if (showClearRecentsConfirm) {
        AlertDialog(
            onDismissRequest = { showClearRecentsConfirm = false },
            containerColor = BgCard,
            title = { Text("최근 재생 비우기") },
            text = { Text("최근 재생 목록 ${visibleRecents.size}개를 모두 지울까요?") },
            confirmButton = {
                Button(onClick = {
                    onClearRecents()
                    showClearRecentsConfirm = false
                }) {
                    Text("지우기")
                }
            },
            dismissButton = {
                TextButton(onClick = { showClearRecentsConfirm = false }) {
                    Text("취소")
                }
            },
        )
    }

    if (exportSnapshot != null && exportTargetTitle != null) {
        val snap = exportSnapshot!!
        val title = exportTargetTitle!!
        val stem = SubtitleCacheStore.sanitizeStem(title)
        val hasDistinctPair = snap.translatedCues > 0 &&
            snap.translatedSrt.isNotBlank() &&
            snap.translatedSrt.trim() != snap.originalSrt.trim()
        AlertDialog(
            onDismissRequest = { exportTargetKey = null; exportTargetTitle = null; exportSnapshot = null },
            containerColor = BgCard,
            title = { Text("캐시된 SRT 내보내기") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(title, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Text("인식 언어: ${snap.sourceLang} · 총 ${snap.totalCues}줄 (번역 ${snap.translatedCues}줄)", color = TextMuted)
                    Text(
                        text = if (hasDistinctPair) {
                            "다운로드 저장 시 $stem.srt + $stem.${snap.sourceLang}.srt 페어로 저장됩니다."
                        } else {
                            "Download/SnapSubPlayer/ 폴더에 SRT 파일로 저장됩니다."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                    )
                }
            },
            confirmButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = {
                        exportTargetKey = null
                        exportTargetTitle = null
                        val suggestedName = if (hasDistinctPair) {
                            "$stem.srt"
                        } else {
                            "$stem.${snap.sourceLang}.srt"
                        }
                        saveSrtPicker.launch(suggestedName)
                    }) {
                        Text("위치 선택")
                    }
                    Button(onClick = {
                        exportTargetKey = null
                        exportTargetTitle = null
                        exportSnapshot = null
                        scope.launch {
                            val res = withContext(Dispatchers.IO) {
                                runCatching {
                                    SubtitleCacheStore.exportToDownloads(context, title, snap)
                                }
                            }
                            exportNotice = res.fold(
                                onSuccess = { files ->
                                    "Download/SnapSubPlayer/ 저장 완료: ${files.joinToString(", ")}" to false
                                },
                                onFailure = { "내보내기 실패: ${it.message}" to true },
                            )
                        }
                    }) {
                        Text("다운로드 저장")
                    }
                }
            },
            dismissButton = {
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    val keyToDelete = exportTargetKey
                    if (keyToDelete != null) {
                        TextButton(onClick = {
                            SubtitleCacheStore.delete(context, keyToDelete)
                            cacheVersion++
                            exportTargetKey = null
                            exportTargetTitle = null
                            exportSnapshot = null
                            exportNotice = "이 영상의 캐시 자막을 삭제했습니다." to false
                        }) {
                            Text("캐시 삭제", color = ErrRed)
                        }
                    }
                    TextButton(onClick = { exportTargetKey = null; exportTargetTitle = null; exportSnapshot = null }) {
                        Text("닫기")
                    }
                }
            },
        )
    }

    if (showAddDialog) {
        NasServerDialog(
            initial = null,
            onDismiss = { showAddDialog = false },
            onConfirm = { server ->
                onAddServer(server)
                showAddDialog = false
            }
        )
    }

    if (editingServer != null) {
        NasServerDialog(
            initial = editingServer,
            onDismiss = { editingServer = null },
            onConfirm = { server ->
                onUpdateServer(server)
                editingServer = null
            }
        )
    }
}

@Composable
private fun RecentMediaCard(
    item: RecentMedia,
    hasCachedSrt: Boolean = false,
    onExportSrt: (() -> Unit)? = null,
    onDeleteCache: (() -> Unit)? = null,
    onClick: () -> Unit,
    onDelete: () -> Unit,
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = BgCard),
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 14.dp, top = 10.dp, bottom = 10.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(Icons.Filled.PlayArrow, contentDescription = null, tint = OkGreen)
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    item.title,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = if (item.lastPositionMs >= 5_000L) {
                        "${item.serverName} · ${LocalVideoStore.formatDuration(item.lastPositionMs)}"
                    } else {
                        item.serverName
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = TextMuted,
                )
            }
            if (hasCachedSrt && onExportSrt != null) {
                IconButton(onClick = onExportSrt) {
                    Icon(
                        Icons.Filled.Download,
                        contentDescription = "SRT 내보내기",
                        tint = OkGreen,
                    )
                }
            }
            if (hasCachedSrt && onDeleteCache != null) {
                IconButton(onClick = onDeleteCache) {
                    Icon(
                        Icons.Filled.SubtitlesOff,
                        contentDescription = "자막 캐시 삭제",
                        tint = ErrRed.copy(alpha = 0.85f),
                    )
                }
            }
            IconButton(onClick = onDelete) {
                Icon(
                    Icons.Filled.Close,
                    contentDescription = "최근 재생에서 삭제",
                    tint = TextMuted,
                )
            }
        }
    }
}

@Composable
private fun NasServerDialog(
    initial: NasServer?,
    onDismiss: () -> Unit,
    onConfirm: (NasServer) -> Unit,
) {
    val isEditing = initial != null
    var name by remember(initial?.id) { mutableStateOf(initial?.name.orEmpty()) }
    var protocol by remember(initial?.id) { mutableStateOf(initial?.protocol ?: NasProtocol.SMB) }
    var host by remember(initial?.id) { mutableStateOf(initial?.host.orEmpty()) }
    var portText by remember(initial?.id) { mutableStateOf((initial?.port ?: 445).toString()) }
    var share by remember(initial?.id) { mutableStateOf(initial?.share.orEmpty()) }
    var basePath by remember(initial?.id) { mutableStateOf(initial?.basePath.orEmpty()) }
    var username by remember(initial?.id) { mutableStateOf(initial?.username.orEmpty()) }
    var password by remember(initial?.id) { mutableStateOf(initial?.password.orEmpty()) }
    var useHttps by remember(initial?.id) { mutableStateOf(initial?.useHttps ?: false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = BgCard,
        title = { Text(if (isEditing) "NAS / 공유 폴더 편집" else "NAS / 공유 폴더 추가") },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = protocol == NasProtocol.SMB,
                        onClick = {
                            protocol = NasProtocol.SMB
                            portText = "445"
                        },
                        label = { Text("SMB2/3") },
                    )
                    FilterChip(
                        selected = protocol == NasProtocol.WEBDAV,
                        onClick = {
                            protocol = NasProtocol.WEBDAV
                            portText = if (useHttps) "443" else "5005"
                        },
                        label = { Text("WebDAV") },
                    )
                }
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("서버 이름 (예: 집 NAS)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = host,
                    onValueChange = { host = it },
                    label = { Text("호스트 / Tailscale IP (예: 100.x.y.z)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = portText,
                    onValueChange = { portText = it },
                    label = { Text("포트") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (protocol == NasProtocol.SMB) {
                    OutlinedTextField(
                        value = share,
                        onValueChange = { share = it },
                        label = { Text("공유 이름 (Share, 예: video)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("HTTPS 사용")
                        Switch(
                            checked = useHttps,
                            onCheckedChange = {
                                useHttps = it
                                if (portText == "5005" && it) portText = "5006"
                                if (portText == "5006" && !it) portText = "5005"
                            },
                        )
                    }
                }
                OutlinedTextField(
                    value = basePath,
                    onValueChange = { basePath = it },
                    label = { Text("기본 폴더 경로 (선택)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = username,
                    onValueChange = { username = it },
                    label = { Text("아이디 (익명 접속 시 비움)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    label = { Text("비밀번호") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            Button(
                enabled = host.isNotBlank() && (protocol == NasProtocol.WEBDAV || share.isNotBlank()),
                onClick = {
                    val defaultPort = if (protocol == NasProtocol.SMB) 445 else if (useHttps) 443 else 80
                    val port = portText.trim().toIntOrNull() ?: defaultPort
                    onConfirm(
                        NasServer(
                            id = initial?.id ?: java.util.UUID.randomUUID().toString(),
                            name = name.trim().ifBlank { host.trim() },
                            protocol = protocol,
                            host = host.trim(),
                            port = port,
                            share = share.trim(),
                            basePath = basePath.trim(),
                            username = username.trim(),
                            password = password,
                            domain = initial?.domain.orEmpty(),
                            useHttps = useHttps,
                        )
                    )
                }
            ) {
                Text(if (isEditing) "저장" else "추가")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("취소")
            }
        }
    )
}
