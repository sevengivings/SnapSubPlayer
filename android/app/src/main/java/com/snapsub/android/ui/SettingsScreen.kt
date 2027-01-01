package com.snapsub.android.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.snapsub.android.data.AppPreferences
import com.snapsub.android.data.PlayerSettings
import com.snapsub.android.data.SubtitleCacheStore
import com.snapsub.android.data.styleLabelKo
import com.snapsub.android.model.ModelManager
import com.snapsub.android.nativebridge.ApiTestResponse
import com.snapsub.android.nativebridge.ProfileSummaryDto
import com.snapsub.android.nativebridge.ProfilesParseResponse
import com.snapsub.android.nativebridge.SnapSubNative
import com.snapsub.android.nativebridge.SupportedLanguageInfo
import com.snapsub.android.ui.theme.BgCard
import com.snapsub.android.ui.theme.BgPanel
import com.snapsub.android.ui.theme.ErrRed
import com.snapsub.android.ui.theme.OkGreen
import com.snapsub.android.ui.theme.TextMuted
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

private data class LanguageOption(
    val code: String,
    val labelKo: String,
    val displayNameEn: String,
    val tzfName: String?,
    val isEastAsia: Boolean,
)

private val EAST_ASIA_ORDER = listOf("ko", "ja", "zh", "yue", "mn")

private val LANG_KO_NAMES = mapOf(
    "ko" to "한국어",
    "ja" to "일본어",
    "zh" to "중국어",
    "yue" to "광둥어",
    "mn" to "몽골어",
    "en" to "영어",
    "fr" to "프랑스어",
    "es" to "스페인어",
    "de" to "독일어",
    "it" to "이탈리아어",
    "pt" to "포르투갈어",
    "ru" to "러시아어",
    "uk" to "우크라이나어",
    "vi" to "베트남어",
    "th" to "태국어",
    "lo" to "라오어",
    "km" to "크메르어",
    "my" to "미얀마어",
    "id" to "인도네시아어",
    "ms" to "말레이어",
    "ar" to "아랍어",
    "hi" to "힌디어",
    "mr" to "마라티어",
    "ur" to "우르두어",
    "bn" to "벵골어",
    "ta" to "타밀어",
    "te" to "텔루구어",
    "tr" to "튀르키예어",
    "az" to "아제르바이잔어",
    "pl" to "폴란드어",
    "cs" to "체코어",
    "sk" to "슬로바키아어",
    "nl" to "네덜란드어",
    "sv" to "스웨덴어",
    "no" to "노르웨이어",
    "da" to "덴마크어",
    "is" to "아이슬란드어",
    "fi" to "핀란드어",
    "hu" to "헝가리어",
    "et" to "에스토니아어",
    "el" to "그리스어",
    "he" to "히브리어",
    "fa" to "페르시아어",
    "bg" to "불가리아어",
    "sr" to "세르비아어",
    "hr" to "크로아티아어",
    "bs" to "보스니아어",
    "sl" to "슬로베니아어",
    "mk" to "마케도니아어",
    "ro" to "루마니아어",
    "sq" to "알바니아어",
    "lt" to "리투아니아어",
    "lv" to "라트비아어",
    "ka" to "조지아어",
    "hy" to "아르메니아어",
    "kk" to "카자흐어",
    "ky" to "키르기스어",
    "uz" to "우즈베크어",
    "be" to "벨라루스어",
)

private fun buildLanguageOptions(supported: List<SupportedLanguageInfo>): List<LanguageOption> {
    val autoOption = LanguageOption(
        code = "auto",
        labelKo = "자동 감지",
        displayNameEn = "Auto Detect (tinylid)",
        tzfName = null,
        isEastAsia = false,
    )
    val byCode = supported.associateBy { it.code.lowercase() }
    val eastAsia = EAST_ASIA_ORDER.mapNotNull { code ->
        byCode[code]?.let { info ->
            LanguageOption(
                code = info.code,
                labelKo = LANG_KO_NAMES[info.code.lowercase()] ?: info.displayName,
                displayNameEn = info.displayName,
                tzfName = info.tzfName,
                isEastAsia = true,
            )
        }
    }
    val eastAsiaCodes = EAST_ASIA_ORDER.toSet()
    val others = supported
        .filter { it.code.lowercase() !in eastAsiaCodes }
        .map { info ->
            LanguageOption(
                code = info.code,
                labelKo = LANG_KO_NAMES[info.code.lowercase()] ?: info.displayName,
                displayNameEn = info.displayName,
                tzfName = info.tzfName,
                isEastAsia = false,
            )
        }
        .sortedWith(
            compareBy<LanguageOption> { if (it.code.equals("en", ignoreCase = true)) 0 else 1 }
                .thenBy { it.labelKo }
                .thenBy { it.displayNameEn }
        )
    return listOf(autoOption) + eastAsia + others
}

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
    val prefs = remember { AppPreferences(context) }
    val json = remember { Json { ignoreUnknownKeys = true } }

    var draft by remember { mutableStateOf(settings) }
    var lastSaved by remember { mutableStateOf(settings) }
    val latestDraft by rememberUpdatedState(draft)
    val latestLastSaved by rememberUpdatedState(lastSaved)
    val latestOnSave by rememberUpdatedState(onSave)

    LaunchedEffect(draft) {
        if (draft == lastSaved) return@LaunchedEffect
        delay(250L)
        latestOnSave(draft)
        lastSaved = draft
    }

    DisposableEffect(Unit) {
        onDispose {
            if (latestDraft != latestLastSaved) {
                latestOnSave(latestDraft)
            }
        }
    }
    var modelStatus by remember { mutableStateOf(modelManager.installedModelSummary(draft.lang)) }
    var modelProgress by remember { mutableStateOf("") }
    var downloadingModel by remember { mutableStateOf(false) }
    var apiTestStatus by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    var testingApi by remember { mutableStateOf(false) }
    var availableModels by remember { mutableStateOf<List<String>>(emptyList()) }
    var showModelPicker by remember { mutableStateOf(false) }
    var showLanguagePicker by remember { mutableStateOf(false) }
    var cacheSummary by remember { mutableStateOf(SubtitleCacheStore.summary(context)) }
    var importedProfiles by remember {
        mutableStateOf(
            runCatching {
                val raw = prefs.loadProfilesJson() ?: return@runCatching emptyList<ProfileSummaryDto>()
                val parsed = json.decodeFromString<ProfilesParseResponse>(
                    SnapSubNative.nativeParseProfilesSummaryJson(raw)
                )
                if (parsed.ok) parsed.profiles else emptyList()
            }.getOrDefault(emptyList())
        )
    }
    var profileStatus by remember { mutableStateOf<Pair<String, Boolean>?>(null) }
    var showProfilePicker by remember { mutableStateOf(false) }

    val importProfilePicker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching {
                    val raw = context.contentResolver.openInputStream(uri)
                        ?.bufferedReader(Charsets.UTF_8)
                        ?.use { it.readText() }
                        ?: error("파일을 읽을 수 없습니다.")
                    val parsed = json.decodeFromString<ProfilesParseResponse>(
                        SnapSubNative.nativeParseProfilesSummaryJson(raw)
                    )
                    if (!parsed.ok) {
                        error(parsed.error ?: "프로필 JSON 파싱 실패")
                    }
                    prefs.saveProfilesJson(raw)
                    parsed.profiles
                }
            }
            res.onSuccess { list ->
                importedProfiles = list
                if (draft.profileName != "없음" && list.none { it.name == draft.profileName }) {
                    draft = draft.copy(profileName = list.firstOrNull()?.name ?: "없음")
                }
                profileStatus = "가져오기 완료 (${list.size}개 프로필)" to true
            }.onFailure { err ->
                profileStatus = "가져오기 실패: ${err.message}" to false
            }
        }
    }

    val languageOptions = remember {
        val supported = runCatching {
            val raw = SnapSubNative.nativeGetSupportedLanguagesJson()
            json.decodeFromString<List<SupportedLanguageInfo>>(raw)
        }.getOrDefault(emptyList())
        buildLanguageOptions(supported)
    }
    val selectedLangOption = languageOptions.find { it.code.equals(draft.lang, ignoreCase = true) }
        ?: languageOptions.first()

    Scaffold(
        containerColor = BgPanel,
        topBar = {
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = BgPanel),
                title = { Text("자막 및 번역 설정") },
                navigationIcon = {
                    IconButton(onClick = {
                        if (draft != lastSaved) {
                            onSave(draft)
                            lastSaved = draft
                        }
                        onBack()
                    }) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "뒤로")
                    }
                },
                actions = {
                    Text(
                        text = "자동 저장",
                        style = MaterialTheme.typography.labelMedium,
                        color = TextMuted,
                        modifier = Modifier.padding(end = 16.dp),
                    )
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
                    OutlinedCard(
                        onClick = { showLanguagePicker = true },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = "음성 언어",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = TextMuted,
                                )
                                val selectedLabel = if (selectedLangOption.code == "auto") {
                                    "자동 감지 (auto)"
                                } else {
                                    "${selectedLangOption.labelKo} · ${selectedLangOption.displayNameEn} (${selectedLangOption.code})"
                                }
                                Text(
                                    text = selectedLabel,
                                    style = MaterialTheme.typography.bodyLarge,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            Icon(
                                Icons.Filled.ArrowDropDown,
                                contentDescription = "음성 언어 선택",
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
                            enabled = !downloadingModel,
                            onClick = {
                                downloadingModel = true
                                scope.launch {
                                    try {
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
                                    } finally {
                                        downloadingModel = false
                                    }
                                }
                            }
                        ) {
                            Text(if (downloadingModel) "다운로드 중..." else "모델 미리 받기")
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
                        trailingIcon = if (availableModels.isNotEmpty()) {
                            {
                                IconButton(onClick = { showModelPicker = true }) {
                                    Icon(
                                        Icons.Filled.ArrowDropDown,
                                        contentDescription = "모델 목록에서 선택",
                                    )
                                }
                            }
                        } else null,
                    )
                    if (availableModels.size > 1) {
                        OutlinedButton(
                            onClick = { showModelPicker = true },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text("감지된 모델 선택 (${availableModels.size}개)")
                        }
                    }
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
                                        val found = parsed.models.ifEmpty {
                                            listOfNotNull(parsed.model?.takeIf { it.isNotBlank() })
                                        }
                                        availableModels = found
                                        apiTestStatus = parsed.message to parsed.ok
                                        if (parsed.ok) {
                                            val shouldOpenPicker = found.size > 1 &&
                                                (draft.apiModel.isBlank() || draft.apiModel !in found)
                                            if (draft.apiModel.isBlank() && found.isNotEmpty()) {
                                                draft = draft.copy(apiModel = found.first())
                                            }
                                            if (shouldOpenPicker) {
                                                showModelPicker = true
                                            }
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
                    Text("자막 수직 위치 (하단 여백): ${draft.subtitleBottomPaddingDp}dp")
                    Slider(
                        value = draft.subtitleBottomPaddingDp.toFloat(),
                        onValueChange = { draft = draft.copy(subtitleBottomPaddingDp = it.toInt()) },
                        valueRange = 8f..180f,
                    )
                    Text("선행 디코딩(Lookahead): ${draft.lookaheadS.toInt()}초")
                    Slider(
                        value = draft.lookaheadS.toFloat(),
                        onValueChange = { draft = draft.copy(lookaheadS = it.toDouble()) },
                        valueRange = 20f..120f,
                    )
                }
            }

            // Translation Profile / Glossary Section
            Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Text("번역 프로필 / 용어집", style = MaterialTheme.typography.titleMedium)
                    Text(
                        "데스크톱 / Kotoba-Whisper-CLI의 translation-profiles.json을 그대로 가져와 고유명사·교정 규칙·필터를 적용합니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                    )
                    OutlinedCard(
                        onClick = { showProfilePicker = true },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text("적용 프로필", style = MaterialTheme.typography.bodySmall, color = TextMuted)
                                val summary = importedProfiles.find { it.name == draft.profileName }
                                val display = if (summary != null) {
                                    "${summary.name} (용어 ${summary.terms} · 교정 ${summary.corrections} · 필터 ${summary.filters})"
                                } else {
                                    draft.profileName.ifBlank { "없음" }
                                }
                                Text(display, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            Icon(Icons.Filled.ArrowDropDown, contentDescription = "프로필 선택")
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        OutlinedButton(onClick = {
                            importProfilePicker.launch(arrayOf("application/json", "text/*", "*/*"))
                        }) {
                            Text("JSON 가져오기")
                        }
                        if (importedProfiles.isNotEmpty()) {
                            OutlinedButton(onClick = {
                                prefs.clearProfilesJson()
                                importedProfiles = emptyList()
                                draft = draft.copy(profileName = "없음")
                                profileStatus = "가져온 프로필을 초기화했습니다." to true
                            }) {
                                Text("초기화")
                            }
                        }
                    }
                    profileStatus?.let { (msg, ok) ->
                        Text(
                            text = msg,
                            color = if (ok) OkGreen else ErrRed,
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
            }

            // Subtitle Cache Section
            Card(colors = CardDefaults.cardColors(containerColor = BgCard)) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("저장된 자막 캐시", style = MaterialTheme.typography.titleMedium)
                    Text(
                        "앱 내부(files/subtitles/)에 생성·번역된 자막을 자동 보관하여 다시 열 때 즉시 복원합니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = TextMuted,
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        val sizeText = if (cacheSummary.totalBytes >= 1024L * 1024L) {
                            "%.1f MiB".format(cacheSummary.totalBytes / (1024.0 * 1024.0))
                        } else {
                            "%.1f KiB".format(cacheSummary.totalBytes / 1024.0)
                        }
                        Text(
                            "캐시: ${cacheSummary.entryCount}개 영상 · $sizeText",
                            color = TextMuted,
                        )
                        OutlinedButton(
                            enabled = cacheSummary.entryCount > 0 || cacheSummary.totalBytes > 0L,
                            onClick = {
                                SubtitleCacheStore.clearAll(context)
                                cacheSummary = SubtitleCacheStore.summary(context)
                            },
                        ) {
                            Text("캐시 비우기")
                        }
                    }
                }
            }
            Spacer(Modifier.height(16.dp))
        }
    }

    if (showProfilePicker) {
        val options = remember(importedProfiles) {
            listOf(ProfileSummaryDto(name = "없음")) + importedProfiles
        }
        AlertDialog(
            onDismissRequest = { showProfilePicker = false },
            containerColor = BgCard,
            title = { Text("번역 프로필 선택") },
            text = {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 360.dp),
                ) {
                    items(options, key = { it.name }) { prof ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable {
                                    draft = draft.copy(profileName = prof.name)
                                    showProfilePicker = false
                                }
                                .padding(vertical = 6.dp, horizontal = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            RadioButton(
                                selected = prof.name == draft.profileName,
                                onClick = {
                                    draft = draft.copy(profileName = prof.name)
                                    showProfilePicker = false
                                },
                            )
                            Spacer(Modifier.width(8.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(prof.name, style = MaterialTheme.typography.bodyMedium)
                                if (prof.name != "없음") {
                                    Text(
                                        "용어 ${prof.terms} · 교정 ${prof.corrections} · 필터 ${prof.filters}",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = TextMuted,
                                    )
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { showProfilePicker = false }) {
                    Text("닫기")
                }
            },
        )
    }

    if (showLanguagePicker) {
        LanguagePickerDialog(
            options = languageOptions,
            selectedCode = draft.lang,
            isPackInstalled = { tzfName -> modelManager.tzfFile(tzfName).isFile },
            onSelect = { opt ->
                draft = draft.copy(lang = opt.code)
                modelStatus = modelManager.installedModelSummary(opt.code)
                showLanguagePicker = false
            },
            onDismiss = { showLanguagePicker = false },
        )
    }

    if (showModelPicker && availableModels.isNotEmpty()) {
        ModelPickerDialog(
            models = availableModels,
            selectedModel = draft.apiModel,
            onSelect = { model ->
                draft = draft.copy(apiModel = model)
                showModelPicker = false
            },
            onDismiss = { showModelPicker = false },
        )
    }
}

@Composable
private fun LanguagePickerDialog(
    options: List<LanguageOption>,
    selectedCode: String,
    isPackInstalled: (String) -> Boolean,
    onSelect: (LanguageOption) -> Unit,
    onDismiss: () -> Unit,
) {
    var query by remember { mutableStateOf("") }
    val trimmed = query.trim()
    val filtered = remember(options, trimmed) {
        if (trimmed.isEmpty()) {
            options
        } else {
            options.filter { opt ->
                opt.code.contains(trimmed, ignoreCase = true) ||
                    opt.labelKo.contains(trimmed, ignoreCase = true) ||
                    opt.displayNameEn.contains(trimmed, ignoreCase = true)
            }
        }
    }
    val autoItem = options.firstOrNull { it.code == "auto" }
    val eastAsiaItems = remember(options) { options.filter { it.isEastAsia } }
    val otherItems = remember(options) { options.filter { it.code != "auto" && !it.isEastAsia } }

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = BgCard,
        title = { Text("음성 인식 언어 선택 (${(options.size - 1).coerceAtLeast(0)}개 지원)") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = query,
                    onValueChange = { query = it },
                    label = { Text("언어 또는 코드 검색 (예: 일본어, ja, English)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                if (filtered.isEmpty()) {
                    Text(
                        "일치하는 언어가 없습니다.",
                        color = TextMuted,
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                } else {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 400.dp),
                    ) {
                        if (trimmed.isEmpty()) {
                            if (autoItem != null) {
                                item(key = "auto") {
                                    LanguageOptionRow(
                                        option = autoItem,
                                        selected = selectedCode.equals(autoItem.code, ignoreCase = true),
                                        installed = false,
                                        onClick = { onSelect(autoItem) },
                                    )
                                }
                            }
                            if (eastAsiaItems.isNotEmpty()) {
                                item(key = "header_east_asia") {
                                    Text(
                                        text = "동아시아",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = OkGreen,
                                        modifier = Modifier.padding(start = 8.dp, top = 10.dp, bottom = 4.dp),
                                    )
                                }
                                items(eastAsiaItems, key = { "ea_${it.code}" }) { opt ->
                                    LanguageOptionRow(
                                        option = opt,
                                        selected = selectedCode.equals(opt.code, ignoreCase = true),
                                        installed = opt.tzfName?.let(isPackInstalled) == true,
                                        onClick = { onSelect(opt) },
                                    )
                                }
                            }
                            if (otherItems.isNotEmpty()) {
                                item(key = "divider_others") {
                                    HorizontalDivider(modifier = Modifier.padding(vertical = 6.dp))
                                }
                                item(key = "header_others") {
                                    Text(
                                        text = "기타 지원 언어",
                                        style = MaterialTheme.typography.labelMedium,
                                        color = TextMuted,
                                        modifier = Modifier.padding(start = 8.dp, top = 2.dp, bottom = 4.dp),
                                    )
                                }
                                items(otherItems, key = { "other_${it.code}" }) { opt ->
                                    LanguageOptionRow(
                                        option = opt,
                                        selected = selectedCode.equals(opt.code, ignoreCase = true),
                                        installed = opt.tzfName?.let(isPackInstalled) == true,
                                        onClick = { onSelect(opt) },
                                    )
                                }
                            }
                        } else {
                            items(filtered, key = { "search_${it.code}" }) { opt ->
                                LanguageOptionRow(
                                    option = opt,
                                    selected = selectedCode.equals(opt.code, ignoreCase = true),
                                    installed = opt.tzfName?.let(isPackInstalled) == true,
                                    onClick = { onSelect(opt) },
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text("닫기")
            }
        },
    )
}

@Composable
private fun LanguageOptionRow(
    option: LanguageOption,
    selected: Boolean,
    installed: Boolean,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(vertical = 6.dp, horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(
            selected = selected,
            onClick = onClick,
        )
        Spacer(Modifier.width(8.dp))
        Column(modifier = Modifier.weight(1f)) {
            val primary = if (option.code == "auto") {
                option.labelKo
            } else if (option.labelKo.equals(option.displayNameEn, ignoreCase = true)) {
                option.displayNameEn
            } else {
                "${option.labelKo} (${option.displayNameEn})"
            }
            Text(
                text = primary,
                style = MaterialTheme.typography.bodyMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val secondary = if (option.tzfName != null) {
                "${option.code} · ${option.tzfName}"
            } else {
                "tinylid 자동 언어 감지"
            }
            Text(
                text = secondary,
                style = MaterialTheme.typography.bodySmall,
                color = TextMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (installed) {
            Spacer(Modifier.width(8.dp))
            Text(
                text = "설치됨",
                style = MaterialTheme.typography.labelSmall,
                color = OkGreen,
            )
        }
    }
}

@Composable
private fun ModelPickerDialog(
    models: List<String>,
    selectedModel: String,
    onSelect: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    var query by remember { mutableStateOf("") }
    val filtered = remember(models, query) {
        val q = query.trim()
        if (q.isEmpty()) models else models.filter { it.contains(q, ignoreCase = true) }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = BgCard,
        title = { Text("번역 모델 선택 (${models.size}개)") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (models.size > 6) {
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        label = { Text("모델 검색...") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (filtered.isEmpty()) {
                    Text(
                        "일치하는 모델이 없습니다.",
                        color = TextMuted,
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                } else {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 360.dp),
                    ) {
                        items(filtered, key = { it }) { model ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { onSelect(model) }
                                    .padding(vertical = 6.dp, horizontal = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                RadioButton(
                                    selected = model == selectedModel,
                                    onClick = { onSelect(model) },
                                )
                                Spacer(Modifier.width(8.dp))
                                Text(
                                    text = model,
                                    style = MaterialTheme.typography.bodyMedium,
                                )
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) {
                Text("닫기")
            }
        },
    )
}
