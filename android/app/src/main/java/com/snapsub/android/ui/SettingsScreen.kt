package com.snapsub.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import com.snapsub.android.data.PlayerSettings
import com.snapsub.android.data.styleLabelKo
import com.snapsub.android.model.ModelManager
import com.snapsub.android.nativebridge.ApiTestResponse
import com.snapsub.android.nativebridge.SnapSubNative
import com.snapsub.android.ui.theme.BgCard
import com.snapsub.android.ui.theme.BgPanel
import com.snapsub.android.ui.theme.ErrRed
import com.snapsub.android.ui.theme.OkGreen
import com.snapsub.android.ui.theme.TextMuted
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

private val QUICK_LANGS = listOf(
    "auto" to "자동 감지",
    "ja" to "일본어",
    "zh" to "중국어",
    "en" to "영어",
    "yue" to "광둥어",
    "fr" to "프랑스어",
    "es" to "스페인어",
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    settings: PlayerSettings,
    onSave: (PlayerSettings) -> Unit,
    onBack: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val modelManager = remember { ModelManager(context) }
    val json = remember { Json { ignoreUnknownKeys = true } }

    var draft by remember(settings) { mutableStateOf(settings) }
    var modelStatus by remember { mutableStateOf(modelManager.installedModelSummary(draft.lang)) }
    var modelProgress by remember { mutableStateOf("") }
    var apiTestStatus by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    var testingApi by remember { mutableStateOf(false) }

    Scaffold(
        containerColor = BgPanel,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = BgPanel),
                title = { Text("자막 및 번역 설정") },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "뒤로")
                    }
                },
                actions = {
                    Button(
                        onClick = {
                            onSave(draft)
                            onBack()
                        },
                        modifier = Modifier.padding(end = 12.dp),
                    ) {
                        Text("저장")
                    }
                }
            )
        }
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            // ASR Section
            Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("온디바이스 음성 인식 (TinyASR)", style = MaterialTheme.typography.titleMedium)
                    Text(
                        "모델 크기: 약 35 MiB · ARM64 NEON 최적화",
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        QUICK_LANGS.take(4).forEach { (code, label) ->
                            FilterChip(
                                selected = draft.lang == code,
                                onClick = {
                                    draft = draft.copy(lang = code)
                                    modelStatus = modelManager.installedModelSummary(code)
                                },
                                label = { Text(label) },
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        QUICK_LANGS.drop(4).forEach { (code, label) ->
                            FilterChip(
                                selected = draft.lang == code,
                                onClick = {
                                    draft = draft.copy(lang = code)
                                    modelStatus = modelManager.installedModelSummary(code)
                                },
                                label = { Text(label) },
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("모델 상태: $modelStatus", color = TextMuted)
                        OutlinedButton(
                            onClick = {
                                scope.launch {
                                    runCatching {
                                        modelManager.ensureVad { msg, _ -> modelProgress = msg }
                                        modelManager.ensureTinylid { msg, _ -> modelProgress = msg }
                                        if (!draft.lang.equals("auto", ignoreCase = true)) {
                                            modelManager.ensureLanguagePack(draft.lang) { msg, _ ->
                                                modelProgress = msg
                                            }
                                        }
                                        modelProgress = "다운로드 완료"
                                        modelStatus = modelManager.installedModelSummary(draft.lang)
                                    }.onFailure { err ->
                                        modelProgress = "실패: ${err.message}"
                                    }
                                }
                            }
                        ) {
                            Text("모델 미리 받기")
                        }
                    }
                    if (modelProgress.isNotBlank()) {
                        Text(modelProgress, style = MaterialTheme.typography.bodySmall, color = TextMuted)
                    }
                }
            }

            // External / Tailscale LLM API Section
            Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("외부 / Tailscale 번역 API", style = MaterialTheme.typography.titleMedium)
                        Switch(
                            checked = draft.translateEnabled,
                            onCheckedChange = { draft = draft.copy(translateEnabled = it) },
                        )
                    }
                    Text(
                        "집 PC(llama-server, Ollama)의 Tailscale IP 또는 OpenAI 호환 API 주소를 입력하세요.",
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                    )
                    OutlinedTextField(
                        value = draft.apiUrl,
                        onValueChange = { draft = draft.copy(apiUrl = it) },
                        label = { Text("API URL (예: http://100.x.y.z:8080)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = draft.apiModel,
                        onValueChange = { draft = draft.copy(apiModel = it) },
                        label = { Text("모델명 (비워두면 자동 감지)") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = draft.apiKey,
                        onValueChange = { draft = draft.copy(apiKey = it) },
                        label = { Text("API Key (선택)") },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val status = apiTestStatus
                        Text(
                            text = status?.first ?: "",
                            color = when (status?.second) {
                                true -> OkGreen
                                false -> ErrRed
                                null -> TextMuted
                            },
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedButton(
                            enabled = !testingApi,
                            onClick = {
                                testingApi = true
                                apiTestStatus = "연결 확인 중..." to true
                                scope.launch {
                                    val raw = withContext(Dispatchers.IO) {
                                        SnapSubNative.nativeTestApiConnection(draft.apiUrl, draft.apiKey)
                                    }
                                    val parsed = runCatching {
                                        json.decodeFromString<ApiTestResponse>(raw)
                                    }.getOrNull()
                                    if (parsed != null) {
                                        apiTestStatus = parsed.message to parsed.ok
                                        if (parsed.ok && draft.apiModel.isBlank() && !parsed.model.isNullOrBlank()) {
                                            draft = draft.copy(apiModel = parsed.model)
                                        }
                                    } else {
                                        apiTestStatus = "응답 파싱 실패" to false
                                    }
                                    testingApi = false
                                }
                            }
                        ) {
                            Text("연결 테스트")
                        }
                    }
                }
            }

            // Subtitle Defaults Section
            Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("재생 및 자막 기본값", style = MaterialTheme.typography.titleMedium)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        listOf("polite", "banmal", "strict-banmal").forEach { style ->
                            FilterChip(
                                selected = draft.style == style,
                                onClick = { draft = draft.copy(style = style) },
                                label = { Text(styleLabelKo(style)) },
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("원문 병기 (Bilingual)")
                        Switch(
                            checked = draft.bilingual,
                            onCheckedChange = { draft = draft.copy(bilingual = it) },
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("NAS의 기존 .srt 자막 자동 사용")
                        Switch(
                            checked = draft.useExistingSrt,
                            onCheckedChange = { draft = draft.copy(useExistingSrt = it) },
                        )
                    }
                    Text("자막 크기: ${draft.fontSizeSp}sp")
                    Slider(
                        value = draft.fontSizeSp.toFloat(),
                        onValueChange = { draft = draft.copy(fontSizeSp = it.toInt()) },
                        valueRange = 14f..34f,
                    )
                    Text("선행 디코딩(Lookahead): ${draft.lookaheadS.toInt()}초")
                    Slider(
                        value = draft.lookaheadS.toFloat(),
                        onValueChange = { draft = draft.copy(lookaheadS = it.toDouble()) },
                        valueRange = 20f..120f,
                    )
                }
            }
            Spacer(Modifier.height(16.dp))
        }
    }
}
