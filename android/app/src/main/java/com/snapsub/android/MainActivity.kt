package com.snapsub.android

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import com.snapsub.android.data.AppPreferences
import com.snapsub.android.data.LOCAL_SERVER_ID
import com.snapsub.android.data.LOCAL_SERVER_NAME
import com.snapsub.android.data.PlaybackTarget
import com.snapsub.android.data.RecentMedia
import com.snapsub.android.ui.LibraryScreen
import com.snapsub.android.ui.PlayerScreen
import com.snapsub.android.ui.SettingsScreen
import com.snapsub.android.ui.theme.SnapSubTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val prefs = AppPreferences(applicationContext)

        setContent {
            SnapSubTheme {
                val navController = rememberNavController()
                var servers by remember { mutableStateOf(prefs.loadServers()) }
                var settings by remember { mutableStateOf(prefs.loadSettings()) }
                var recents by remember { mutableStateOf(prefs.loadRecents()) }
                var pendingPlay by remember { mutableStateOf<PlaybackTarget?>(null) }

                NavHost(navController = navController, startDestination = "library") {
                    composable("library") {
                        LibraryScreen(
                            servers = servers,
                            recents = recents,
                            onAddServer = { newServer ->
                                val updated = servers + newServer
                                servers = updated
                                prefs.saveServers(updated)
                            },
                            onUpdateServer = { editedServer ->
                                prefs.updateServer(editedServer)
                                servers = prefs.loadServers()
                                recents = prefs.loadRecents()
                            },
                            onDeleteServer = { id ->
                                val updated = servers.filterNot { it.id == id }
                                servers = updated
                                prefs.saveServers(updated)
                            },
                            onOpenSettings = {
                                navController.navigate("settings")
                            },
                            onPlayMedia = { server, path, title ->
                                val recent = RecentMedia(
                                    serverId = server.id,
                                    serverName = server.name,
                                    path = path,
                                    title = title,
                                )
                                prefs.upsertRecent(recent)
                                recents = prefs.loadRecents()
                                pendingPlay = PlaybackTarget.Nas(server, path, title)
                                navController.navigate("player")
                            },
                            onPlayLocalMedia = { uriString, title ->
                                val recent = RecentMedia(
                                    serverId = LOCAL_SERVER_ID,
                                    serverName = LOCAL_SERVER_NAME,
                                    path = uriString,
                                    title = title,
                                )
                                prefs.upsertRecent(recent)
                                recents = prefs.loadRecents()
                                pendingPlay = PlaybackTarget.Local(uriString, title)
                                navController.navigate("player")
                            },
                            onDeleteRecent = { item ->
                                prefs.removeRecent(item.serverId, item.path)
                                recents = prefs.loadRecents()
                            },
                            onClearRecents = {
                                prefs.clearRecents()
                                recents = emptyList()
                            },
                        )
                    }
                    composable("settings") {
                        SettingsScreen(
                            settings = settings,
                            onSave = { updated ->
                                settings = updated
                                prefs.saveSettings(updated)
                            },
                            onBack = { navController.popBackStack() }
                        )
                    }
                    composable("player") {
                        val target = pendingPlay
                        if (target == null) {
                            navController.popBackStack()
                        } else {
                            PlayerScreen(
                                target = target,
                                settings = settings,
                                initialResumePositionMs = prefs.getPlaybackPosition(target.key),
                                onSavePlaybackPosition = { posMs, durMs ->
                                    prefs.savePlaybackPosition(target, posMs, durMs)
                                    recents = prefs.loadRecents()
                                },
                                onSettingsChange = { updated ->
                                    settings = updated
                                    prefs.saveSettings(updated)
                                },
                                onBack = { navController.popBackStack() }
                            )
                        }
                    }
                }
            }
        }
    }
}
