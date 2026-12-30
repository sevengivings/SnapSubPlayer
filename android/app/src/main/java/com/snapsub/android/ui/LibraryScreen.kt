package com.snapsub.android.ui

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
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Movie
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Storage
import androidx.compose.material.icons.filled.Subtitles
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.snapsub.android.data.NasProtocol
import com.snapsub.android.data.NasServer
import com.snapsub.android.data.RecentMedia
import com.snapsub.android.nas.NasEntry
import com.snapsub.android.nas.createNasClient
import com.snapsub.android.nas.parentNasPath
import com.snapsub.android.ui.theme.AccentBlue
import com.snapsub.android.ui.theme.BgCard
import com.snapsub.android.ui.theme.BgPanel
import com.snapsub.android.ui.theme.ErrRed
import com.snapsub.android.ui.theme.OkGreen
import com.snapsub.android.ui.theme.TextMuted
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibraryScreen(
    servers: List<NasServer>,
    recents: List<RecentMedia>,
    onAddServer: (NasServer) -> Unit,
    onDeleteServer: (String) -> Unit,
    onOpenSettings: () -> Unit,
    onPlayMedia: (server: NasServer, path: String, title: String) -> Unit,
) {
    var activeServer by remember { mutableStateOf<NasServer?>(null) }
    var currentPath by remember { mutableStateOf("") }
    var entries by remember { mutableStateOf<List<NasEntry>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var showAddDialog by remember { mutableStateOf(false) }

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
                    if (srv == null) {
                        Text("SnapSubPlayer")
                    } else {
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
                },
                navigationIcon = {
                    if (activeServer != null) {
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
                    IconButton(onClick = onOpenSettings) {
                        Icon(Icons.Filled.Settings, contentDescription = "설정")
                    }
                }
            )
        },
        floatingActionButton = {
            if (activeServer == null) {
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
        if (srv == null) {
            LazyColumn(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(padding)
                    .padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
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
                                IconButton(onClick = { onDeleteServer(server.id) }) {
                                    Icon(Icons.Filled.Delete, contentDescription = "삭제", tint = TextMuted)
                                }
                            }
                        }
                    }
                }

                if (recents.isNotEmpty()) {
                    item {
                        Text(
                            "최근 재생",
                            style = MaterialTheme.typography.titleMedium,
                            modifier = Modifier.padding(top = 12.dp),
                        )
                    }
                    items(recents) { item ->
                        val matchServer = servers.find { it.id == item.serverId }
                        if (matchServer != null) {
                            Card(
                                colors = CardDefaults.cardColors(containerColor = BgCard),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { onPlayMedia(matchServer, item.path, item.title) }
                            ) {
                                Row(
                                    modifier = Modifier.padding(14.dp),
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
                                            item.serverName,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = TextMuted,
                                        )
                                    }
                                }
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

    if (showAddDialog) {
        AddNasServerDialog(
            onDismiss = { showAddDialog = false },
            onConfirm = { server ->
                onAddServer(server)
                showAddDialog = false
            }
        )
    }
}

@Composable
private fun AddNasServerDialog(
    onDismiss: () -> Unit,
    onConfirm: (NasServer) -> Unit,
) {
    var name by remember { mutableStateOf("") }
    var protocol by remember { mutableStateOf(NasProtocol.SMB) }
    var host by remember { mutableStateOf("") }
    var portText by remember { mutableStateOf("445") }
    var share by remember { mutableStateOf("") }
    var basePath by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var useHttps by remember { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = BgCard,
        title = { Text("NAS / 공유 폴더 추가") },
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
                            name = name.trim().ifBlank { host.trim() },
                            protocol = protocol,
                            host = host.trim(),
                            port = port,
                            share = share.trim(),
                            basePath = basePath.trim(),
                            username = username.trim(),
                            password = password,
                            useHttps = useHttps,
                        )
                    )
                }
            ) {
                Text("추가")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("취소")
            }
        }
    )
}
