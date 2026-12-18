package com.vouy.mobile

import android.content.Context
import android.net.Uri
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.net.HttpURLConnection
import java.net.URL

enum class ConnectionMode(val id: String, val title: String, val placeholder: String) {
    LOCAL("local", "Local Network", "http://192.168.1.24:8787"),
    TUNNEL("tunnel", "Tunnel", "https://vouy-mac.trycloudflare.com"),
    HOSTED("hosted", "Hosted", "https://vouy.example.com");

    companion object {
        fun fromId(raw: String?): ConnectionMode? =
            entries.firstOrNull { it.id.equals(raw?.trim(), ignoreCase = true) }
    }
}

data class ConnectionConfig(
    val mode: ConnectionMode = ConnectionMode.LOCAL,
    val serverUrl: String = "",
    val token: String = ""
) {
    val normalizedUrl: String
        get() = serverUrl.trim().trimEnd('/')

    val isConfigured: Boolean
        get() = normalizedUrl.isNotEmpty()
}

data class QrPairingPayload(
    val url: String,
    val token: String,
    val mode: ConnectionMode
)

data class ChatMessage(
    val id: String,
    val isUser: Boolean,
    val text: String,
    val meta: String = "",
    val isPending: Boolean = false
)

data class ChatThreadSummary(
    val id: String,
    val title: String,
    val projectName: String,
    val updatedLabel: String
)

data class RemoteProject(
    val name: String,
    val path: String,
    val threadCount: Int
)

class VouyClient(context: Context) {
    private val prefs = context.getSharedPreferences("vouy.mobile.prefs", Context.MODE_PRIVATE)

    fun loadConfig(): ConnectionConfig {
        val url = prefs.getString("server_url", "") ?: ""
        val token = prefs.getString("token", "") ?: ""
        val mode = ConnectionMode.fromId(prefs.getString("mode", null)) ?: ConnectionMode.LOCAL
        return ConnectionConfig(mode = mode, serverUrl = url, token = token)
    }

    fun saveConfig(config: ConnectionConfig) {
        prefs.edit()
            .putString("server_url", config.serverUrl.trim())
            .putString("token", config.token.trim())
            .putString("mode", config.mode.id)
            .apply()
    }

    fun clearConfig() {
        prefs.edit()
            .remove("server_url")
            .remove("token")
            .remove("mode")
            .apply()
    }

    fun loadPreset(): VouyPreset {
        val raw = prefs.getString("preset", VouyPreset.Paper.name)
        return VouyPreset.entries.firstOrNull { it.name == raw } ?: VouyPreset.Paper
    }

    fun savePreset(preset: VouyPreset) {
        prefs.edit().putString("preset", preset.name).apply()
    }

    fun parseQrPayload(raw: String): QrPairingPayload? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null

        if (trimmed.startsWith("{")) {
            return runCatching {
                val obj = JSONObject(trimmed)
                val url = obj.optString("url").ifEmpty { obj.optString("serverUrl") }.trim()
                if (url.isEmpty()) return null
                val token = obj.optString("token").ifEmpty { obj.optString("passkey") }.trim()
                val mode = ConnectionMode.fromId(obj.optString("mode")) ?: inferMode(url)
                QrPairingPayload(url = url, token = token, mode = mode)
            }.getOrNull()
        }

        val uri = runCatching { Uri.parse(trimmed) }.getOrNull() ?: return null
        if (uri.scheme.equals("vouy", ignoreCase = true)) {
            val url = (uri.getQueryParameter("url") ?: uri.getQueryParameter("server"))?.trim().orEmpty()
            if (url.isEmpty()) return null
            val token = (uri.getQueryParameter("token") ?: uri.getQueryParameter("passkey"))?.trim().orEmpty()
            val mode = ConnectionMode.fromId(uri.getQueryParameter("mode")) ?: inferMode(url)
            return QrPairingPayload(url = url, token = token, mode = mode)
        }

        if (uri.scheme.equals("http", ignoreCase = true) || uri.scheme.equals("https", ignoreCase = true)) {
            return QrPairingPayload(url = trimmed, token = "", mode = inferMode(trimmed))
        }

        return null
    }

    private fun inferMode(url: String): ConnectionMode {
        val lower = url.lowercase()
        return when {
            lower.contains("trycloudflare") || lower.contains("ngrok") || lower.contains("tunnel") -> ConnectionMode.TUNNEL
            lower.contains("localhost") || lower.contains("127.0.0.1") || lower.contains(".local") || lower.contains("192.168.") -> ConnectionMode.LOCAL
            else -> ConnectionMode.HOSTED
        }
    }

    suspend fun connectAndVerify(config: ConnectionConfig): Pair<ConnectionConfig, Result<List<RemoteProject>>> =
        withContext(Dispatchers.IO) {
            var activeConfig = config
            saveConfig(activeConfig)

            val health = request(activeConfig.normalizedUrl, "/health", "GET", null, null)
            if (health.isFailure) {
                return@withContext activeConfig to Result.failure(health.exceptionOrNull()!!)
            }

            var projectsResult = fetchProjects(activeConfig)
            if (projectsResult.isFailure && activeConfig.token.isNotEmpty()) {
                val msg = projectsResult.exceptionOrNull()?.message.orEmpty()
                if (msg.contains("401")) {
                    val exchanged = loginWithPasskey(activeConfig.normalizedUrl, activeConfig.token)
                    if (exchanged != null) {
                        activeConfig = activeConfig.copy(token = exchanged)
                        saveConfig(activeConfig)
                        projectsResult = fetchProjects(activeConfig)
                    }
                }
            }

            activeConfig to projectsResult
        }

    suspend fun sendTask(config: ConnectionConfig, prompt: String, projectPath: String? = null): Result<String> =
        withContext(Dispatchers.IO) {
            if (!config.isConfigured) {
                return@withContext Result.failure(IllegalStateException("Connect to your desktop Vouy server first."))
            }

            val body = JSONObject().apply {
                put("prompt", prompt)
                if (!projectPath.isNullOrBlank()) put("cwd", projectPath)
            }.toString()

            val res = request(config.normalizedUrl, "/api/task", "POST", activeToken = config.token, jsonBody = body)
            res.mapCatching { raw ->
                val obj = JSONObject(raw)
                obj.optString("reply").ifEmpty { obj.optString("message").ifEmpty { "Completed." } }
            }
        }

    suspend fun triggerTide(config: ConnectionConfig, name: String, prompt: String): Result<String> =
        withContext(Dispatchers.IO) {
            if (!config.isConfigured) {
                return@withContext Result.failure(IllegalStateException("Connect to your desktop Vouy server first."))
            }
            val body = JSONObject().apply {
                put("name", name)
                put("prompt", prompt)
            }.toString()
            request(config.normalizedUrl, "/api/tides/trigger", "POST", config.token, body).mapCatching { raw ->
                JSONObject(raw).optString("reply").ifEmpty { "Triggered." }
            }
        }

    private fun loginWithPasskey(baseUrl: String, passkey: String): String? {
        val body = JSONObject().put("passkey", passkey).toString()
        val res = request(baseUrl, "/auth/login", "POST", null, body)
        val raw = res.getOrNull() ?: return null
        return runCatching { JSONObject(raw).optString("token").takeIf { it.isNotEmpty() } }.getOrNull()
    }

    private fun fetchProjects(config: ConnectionConfig): Result<List<RemoteProject>> {
        val statusRes = request(config.normalizedUrl, "/api/status", "GET", config.token, null)
        if (statusRes.isFailure) return Result.failure(statusRes.exceptionOrNull()!!)

        val projRes = request(config.normalizedUrl, "/api/projects", "GET", config.token, null)
        if (projRes.isFailure) return Result.success(emptyList())

        return projRes.mapCatching { raw ->
            val arr = JSONObject(raw).optJSONArray("projects") ?: return@mapCatching emptyList()
            buildList {
                for (i in 0 until arr.length()) {
                    val obj = arr.getJSONObject(i)
                    val threads = obj.optJSONArray("threads")?.length() ?: 0
                    add(
                        RemoteProject(
                            name = obj.optString("name", "Project"),
                            path = obj.optString("path", ""),
                            threadCount = threads
                        )
                    )
                }
            }
        }
    }

    private fun request(
        baseUrl: String,
        path: String,
        method: String,
        activeToken: String?,
        jsonBody: String?
    ): Result<String> = runCatching {
        val conn = (URL("$baseUrl$path").openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 8000
            readTimeout = 45000
            setRequestProperty("Accept", "application/json")
            if (!activeToken.isNullOrBlank()) {
                setRequestProperty("Authorization", "Bearer $activeToken")
            }
            if (jsonBody != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
                OutputStreamWriter(outputStream, Charsets.UTF_8).use { it.write(jsonBody) }
            }
        }

        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val text = stream?.use { BufferedReader(InputStreamReader(it, Charsets.UTF_8)).readText() }.orEmpty()
        if (code !in 200..299) {
            val detail = runCatching { JSONObject(text).optString("error") }.getOrNull().orEmpty()
            throw IllegalStateException(if (detail.isNotEmpty()) detail else "HTTP $code")
        }
        text
    }
}
