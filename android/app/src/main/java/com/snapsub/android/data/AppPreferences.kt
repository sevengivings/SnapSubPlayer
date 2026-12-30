package com.snapsub.android.data

import android.content.Context
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

class AppPreferences(context: Context) {
    private val prefs = context.getSharedPreferences("snapsub_prefs", Context.MODE_PRIVATE)
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    fun loadServers(): List<NasServer> {
        val raw = prefs.getString(KEY_SERVERS, null) ?: return emptyList()
        return runCatching { json.decodeFromString<List<NasServer>>(raw) }.getOrDefault(emptyList())
    }

    fun saveServers(servers: List<NasServer>) {
        prefs.edit().putString(KEY_SERVERS, json.encodeToString(servers)).apply()
    }

    fun loadSettings(): PlayerSettings {
        val raw = prefs.getString(KEY_SETTINGS, null) ?: return PlayerSettings()
        return runCatching { json.decodeFromString<PlayerSettings>(raw) }.getOrDefault(PlayerSettings())
    }

    fun saveSettings(settings: PlayerSettings) {
        prefs.edit().putString(KEY_SETTINGS, json.encodeToString(settings)).apply()
    }

    fun loadRecents(): List<RecentMedia> {
        val raw = prefs.getString(KEY_RECENTS, null) ?: return emptyList()
        return runCatching { json.decodeFromString<List<RecentMedia>>(raw) }.getOrDefault(emptyList())
    }

    fun upsertRecent(item: RecentMedia) {
        val current = loadRecents()
            .filterNot { it.serverId == item.serverId && it.path == item.path }
        val updated = (listOf(item) + current).take(20)
        prefs.edit().putString(KEY_RECENTS, json.encodeToString(updated)).apply()
    }

    companion object {
        private const val KEY_SERVERS = "nas_servers"
        private const val KEY_SETTINGS = "player_settings"
        private const val KEY_RECENTS = "recent_media"
    }
}
