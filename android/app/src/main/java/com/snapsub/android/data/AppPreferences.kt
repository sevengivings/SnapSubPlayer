package com.snapsub.android.data

import android.content.Context
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.io.File

class AppPreferences(context: Context) {
    private val appContext = context.applicationContext
    private val prefs = appContext.getSharedPreferences("snapsub_prefs", Context.MODE_PRIVATE)
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    fun loadServers(): List<NasServer> {
        val raw = prefs.getString(KEY_SERVERS, null) ?: return emptyList()
        val decrypted = SecureStorage.decrypt(raw)
        if (decrypted.isBlank()) return emptyList()
        val list = runCatching { json.decodeFromString<List<NasServer>>(decrypted) }.getOrDefault(emptyList())
        if (!SecureStorage.isEncrypted(raw) && list.isNotEmpty()) {
            saveServers(list)
        }
        return list
    }

    fun saveServers(servers: List<NasServer>) {
        val encrypted = SecureStorage.encrypt(json.encodeToString(servers))
        prefs.edit().putString(KEY_SERVERS, encrypted).apply()
    }

    fun loadSettings(): PlayerSettings {
        val raw = prefs.getString(KEY_SETTINGS, null) ?: return PlayerSettings()
        val decrypted = SecureStorage.decrypt(raw)
        if (decrypted.isBlank()) return PlayerSettings()
        val settings = runCatching { json.decodeFromString<PlayerSettings>(decrypted) }.getOrDefault(PlayerSettings())
        if (!SecureStorage.isEncrypted(raw)) {
            saveSettings(settings)
        }
        return settings
    }

    fun saveSettings(settings: PlayerSettings) {
        val encrypted = SecureStorage.encrypt(json.encodeToString(settings))
        prefs.edit().putString(KEY_SETTINGS, encrypted).apply()
    }

    fun loadRecents(): List<RecentMedia> {
        val raw = prefs.getString(KEY_RECENTS, null) ?: return emptyList()
        return runCatching { json.decodeFromString<List<RecentMedia>>(raw) }.getOrDefault(emptyList())
    }

    fun upsertRecent(item: RecentMedia) {
        val currentList = loadRecents()
        val existing = currentList.find { it.serverId == item.serverId && it.path == item.path }
        val merged = if (item.lastPositionMs == 0L && existing != null && existing.lastPositionMs > 0L) {
            item.copy(lastPositionMs = existing.lastPositionMs)
        } else {
            item
        }
        val current = currentList.filterNot { it.serverId == item.serverId && it.path == item.path }
        val updated = (listOf(merged) + current).take(20)
        prefs.edit().putString(KEY_RECENTS, json.encodeToString(updated)).apply()
    }

    fun getPlaybackPosition(targetKey: String): Long {
        val map = loadPositions()
        val pos = map[targetKey] ?: 0L
        return if (pos >= 5_000L) pos else 0L
    }

    fun savePlaybackPosition(target: PlaybackTarget, positionMs: Long, durationMs: Long) {
        val safeEnd = if (durationMs > 10_000L) {
            (durationMs * 0.95).toLong().coerceAtMost(durationMs - 5_000L)
        } else {
            Long.MAX_VALUE
        }
        val normalized = if (positionMs < 5_000L || positionMs >= safeEnd) 0L else positionMs

        val map = loadPositions().toMutableMap()
        if (normalized == 0L) {
            map.remove(target.key)
        } else {
            map[target.key] = normalized
            if (map.size > 200) {
                val oldestKey = map.keys.firstOrNull()
                if (oldestKey != null) map.remove(oldestKey)
            }
        }
        prefs.edit().putString(KEY_POSITIONS, json.encodeToString(map)).apply()

        val recServerId = when (target) {
            is PlaybackTarget.Nas -> target.server.id
            is PlaybackTarget.Local -> LOCAL_SERVER_ID
        }
        val recPath = when (target) {
            is PlaybackTarget.Nas -> target.path
            is PlaybackTarget.Local -> target.uriString
        }
        val currentRecents = loadRecents()
        if (currentRecents.any { it.serverId == recServerId && it.path == recPath }) {
            val updated = currentRecents.map { r ->
                if (r.serverId == recServerId && r.path == recPath) {
                    r.copy(lastPositionMs = normalized)
                } else {
                    r
                }
            }
            prefs.edit().putString(KEY_RECENTS, json.encodeToString(updated)).apply()
        }
    }

    private fun loadPositions(): Map<String, Long> {
        val raw = prefs.getString(KEY_POSITIONS, null) ?: return emptyMap()
        return runCatching { json.decodeFromString<Map<String, Long>>(raw) }.getOrDefault(emptyMap())
    }

    fun removeRecent(serverId: String, path: String) {
        val updated = loadRecents()
            .filterNot { it.serverId == serverId && it.path == path }
        prefs.edit().putString(KEY_RECENTS, json.encodeToString(updated)).apply()
    }

    fun clearRecents() {
        prefs.edit().remove(KEY_RECENTS).apply()
    }

    fun updateServer(updated: NasServer) {
        val servers = loadServers().map { if (it.id == updated.id) updated else it }
        saveServers(servers)
        val recents = loadRecents()
        if (recents.any { it.serverId == updated.id && it.serverName != updated.name }) {
            val newRecents = recents.map { r ->
                if (r.serverId == updated.id) r.copy(serverName = updated.name) else r
            }
            prefs.edit().putString(KEY_RECENTS, json.encodeToString(newRecents)).apply()
        }
    }

    fun saveProfilesJson(raw: String) {
        val file = profilesFile(appContext)
        file.parentFile?.mkdirs()
        file.writeText(raw, Charsets.UTF_8)
    }

    fun loadProfilesJson(): String? = loadProfilesJson(appContext)

    fun clearProfilesJson() {
        val file = profilesFile(appContext)
        if (file.exists()) file.delete()
    }

    companion object {
        private const val KEY_SERVERS = "nas_servers"
        private const val KEY_SETTINGS = "player_settings"
        private const val KEY_RECENTS = "recent_media"
        private const val KEY_POSITIONS = "playback_positions"

        private fun profilesFile(context: Context): File =
            File(context.filesDir, "config/translation-profiles.json")

        fun loadProfilesJson(context: Context): String? {
            val file = profilesFile(context)
            return if (file.isFile) runCatching { file.readText(Charsets.UTF_8) }.getOrNull() else null
        }
    }
}
