#define XR_USE_PLATFORM_ANDROID
#define XR_USE_GRAPHICS_API_OPENGL_ES

#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <GLES2/gl2ext.h>
#include <android/log.h>
#include <jni.h>
#include <openxr/openxr.h>
#include <openxr/openxr_platform.h>
#include <sys/resource.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#define LOG_TAG "SnapSubVR"
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, LOG_TAG, __VA_ARGS__)
#define LOGW(...) __android_log_print(ANDROID_LOG_WARN, LOG_TAG, __VA_ARGS__)
#define LOGE(...) __android_log_print(ANDROID_LOG_ERROR, LOG_TAG, __VA_ARGS__)

namespace {

constexpr int32_t kDirectVideoW = 2048;
constexpr int32_t kDirectVideoH = 1024;
constexpr int32_t kSubQuadWidth = 1280;
constexpr int32_t kSubQuadHeight = 280;
constexpr int32_t kOscQuadWidth = 1280;
constexpr int32_t kOscQuadHeight = 480;
constexpr int32_t kToastQuadWidth = 960;
constexpr int32_t kToastQuadHeight = 140;

constexpr float kOscDistanceM = 1.9f;
constexpr float kOscPitchDeg = -14.0f;
constexpr float kOscWidthM = 1.55f;
constexpr float kOscHeightM = kOscWidthM * (static_cast<float>(kOscQuadHeight) / static_cast<float>(kOscQuadWidth));

constexpr float kToastDistanceM = 2.2f;
constexpr float kToastPitchDeg = 10.0f;
constexpr float kToastWidthM = 1.05f;
constexpr float kToastHeightM = kToastWidthM * (static_cast<float>(kToastQuadHeight) / static_cast<float>(kToastQuadWidth));

constexpr float kMinSubDistM = 1.5f;
constexpr float kMaxSubDistM = 8.0f;

constexpr float kPi = 3.14159265358979323846f;
constexpr float kDegToRad = kPi / 180.0f;
constexpr float kRadToDeg = 180.0f / kPi;

// Must match VrNativeBridge constants in Kotlin
constexpr int kActionPlayPause = 1;
constexpr int kActionExit = 2;
constexpr int kActionCycleMode = 3;
constexpr int kActionRecenter = 4;
constexpr int kActionSeek = 5;
constexpr int kActionSubAngle = 6;
constexpr int kActionSubDepth = 7;
constexpr int kActionToggleBilingual = 9;
constexpr int kActionOscOpened = 10;
constexpr int kActionXrQuit = 11;
constexpr int kActionCycleStereo = 12;
constexpr int kActionHandHint = 13;

struct Quat {
    float x = 0.0f, y = 0.0f, z = 0.0f, w = 1.0f;
};

struct Vec3 {
    float x = 0.0f, y = 0.0f, z = 0.0f;
};

static Vec3 vecAdd(const Vec3& a, const Vec3& b) { return {a.x + b.x, a.y + b.y, a.z + b.z}; }
static Vec3 vecSub(const Vec3& a, const Vec3& b) { return {a.x - b.x, a.y - b.y, a.z - b.z}; }
static Vec3 vecScale(const Vec3& v, float s) { return {v.x * s, v.y * s, v.z * s}; }
static float vecDot(const Vec3& a, const Vec3& b) { return a.x * b.x + a.y * b.y + a.z * b.z; }
static Vec3 vecCross(const Vec3& a, const Vec3& b) {
    return {
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    };
}
static Vec3 vecNormalize(const Vec3& v) {
    float len = std::sqrt(vecDot(v, v));
    if (len < 1e-6f) return {0.0f, 0.0f, 0.0f};
    return vecScale(v, 1.0f / len);
}

static Quat quatFromAxisAngle(float ax, float ay, float az, float angleRad) {
    float half = angleRad * 0.5f;
    float s = std::sin(half);
    return {ax * s, ay * s, az * s, std::cos(half)};
}

static Quat quatMul(const Quat& a, const Quat& b) {
    return {
        a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    };
}

static Quat quatNormalize(const Quat& q) {
    float len = std::sqrt(q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w);
    if (len < 1e-6f) return {0.0f, 0.0f, 0.0f, 1.0f};
    float inv = 1.0f / len;
    return {q.x * inv, q.y * inv, q.z * inv, q.w * inv};
}

static Vec3 quatRotate(const Quat& q, const Vec3& v) {
    float tx = 2.0f * (q.y * v.z - q.z * v.y);
    float ty = 2.0f * (q.z * v.x - q.x * v.z);
    float tz = 2.0f * (q.x * v.y - q.y * v.x);
    return {
        v.x + q.w * tx + (q.y * tz - q.z * ty),
        v.y + q.w * ty + (q.z * tx - q.x * tz),
        v.z + q.w * tz + (q.x * ty - q.y * tx),
    };
}

static float wrapAngleRad(float a) {
    while (a > kPi) a -= 2.0f * kPi;
    while (a < -kPi) a += 2.0f * kPi;
    return a;
}

static void extractYawPitchFromDir(const Vec3& dir, float& yaw, float& pitch) {
    yaw = std::atan2(-dir.x, -dir.z);
    float horiz = std::sqrt(dir.x * dir.x + dir.z * dir.z);
    pitch = std::atan2(dir.y, std::max(horiz, 1e-4f));
}

static void extractYawPitch(const Quat& q, float& yaw, float& pitch) {
    Vec3 fwd = quatRotate(q, {0.0f, 0.0f, -1.0f});
    extractYawPitchFromDir(fwd, yaw, pitch);
}

static void mat4Identity(float m[16]) {
    std::memset(m, 0, sizeof(float) * 16);
    m[0] = m[5] = m[10] = m[15] = 1.0f;
}

static void mat4Mul(float out[16], const float a[16], const float b[16]) {
    float r[16];
    for (int col = 0; col < 4; ++col) {
        for (int row = 0; row < 4; ++row) {
            r[col * 4 + row] =
                a[0 * 4 + row] * b[col * 4 + 0] +
                a[1 * 4 + row] * b[col * 4 + 1] +
                a[2 * 4 + row] * b[col * 4 + 2] +
                a[3 * 4 + row] * b[col * 4 + 3];
        }
    }
    std::memcpy(out, r, sizeof(r));
}

static void mat4FromPose(float out[16], const XrVector3f& pos, const Quat& q) {
    float x2 = q.x + q.x, y2 = q.y + q.y, z2 = q.z + q.z;
    float xx = q.x * x2, xy = q.x * y2, xz = q.x * z2;
    float yy = q.y * y2, yz = q.y * z2, zz = q.z * z2;
    float wx = q.w * x2, wy = q.w * y2, wz = q.w * z2;

    out[0] = 1.0f - (yy + zz);
    out[1] = xy + wz;
    out[2] = xz - wy;
    out[3] = 0.0f;

    out[4] = xy - wz;
    out[5] = 1.0f - (xx + zz);
    out[6] = yz + wx;
    out[7] = 0.0f;

    out[8] = xz + wy;
    out[9] = yz - wx;
    out[10] = 1.0f - (xx + yy);
    out[11] = 0.0f;

    out[12] = pos.x;
    out[13] = pos.y;
    out[14] = pos.z;
    out[15] = 1.0f;
}

static void mat4InvertRigid(float out[16], const float m[16]) {
    out[0] = m[0]; out[1] = m[4]; out[2] = m[8];  out[3] = 0.0f;
    out[4] = m[1]; out[5] = m[5]; out[6] = m[9];  out[7] = 0.0f;
    out[8] = m[2]; out[9] = m[6]; out[10] = m[10]; out[11] = 0.0f;
    float tx = m[12], ty = m[13], tz = m[14];
    out[12] = -(out[0] * tx + out[4] * ty + out[8] * tz);
    out[13] = -(out[1] * tx + out[5] * ty + out[9] * tz);
    out[14] = -(out[2] * tx + out[6] * ty + out[10] * tz);
    out[15] = 1.0f;
}

static void mat4CreateProjectionFov(float out[16], const XrFovf& fov, float nearZ, float farZ) {
    float tanLeft = std::tan(fov.angleLeft);
    float tanRight = std::tan(fov.angleRight);
    float tanDown = std::tan(fov.angleDown);
    float tanUp = std::tan(fov.angleUp);

    float tanW = tanRight - tanLeft;
    float tanH = tanUp - tanDown;

    std::memset(out, 0, sizeof(float) * 16);
    out[0] = 2.0f / tanW;
    out[5] = 2.0f / tanH;
    out[8] = (tanRight + tanLeft) / tanW;
    out[9] = (tanUp + tanDown) / tanH;
    out[10] = -(farZ + nearZ) / (farZ - nearZ);
    out[11] = -1.0f;
    out[14] = -(2.0f * farZ * nearZ) / (farZ - nearZ);
}

static void checkAndClearJniException(JNIEnv* env, const char* where) {
    if (env->ExceptionCheck()) {
        LOGE("JNI exception in %s", where);
        env->ExceptionDescribe();
        env->ExceptionClear();
    }
}

static bool hasExtension(const std::vector<XrExtensionProperties>& exts, const char* name) {
    for (const auto& e : exts) {
        if (std::strcmp(e.extensionName, name) == 0) return true;
    }
    return false;
}

static GLuint compileShader(GLenum type, const char* src) {
    GLuint s = glCreateShader(type);
    glShaderSource(s, 1, &src, nullptr);
    glCompileShader(s);
    GLint ok = 0;
    glGetShaderiv(s, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        char buf[1024];
        glGetShaderInfoLog(s, sizeof(buf), nullptr, buf);
        LOGE("Shader compile failed: %s", buf);
        glDeleteShader(s);
        return 0;
    }
    return s;
}

static GLuint linkProgram(const char* vsSrc, const char* fsSrc) {
    GLuint vs = compileShader(GL_VERTEX_SHADER, vsSrc);
    GLuint fs = compileShader(GL_FRAGMENT_SHADER, fsSrc);
    if (!vs || !fs) {
        if (vs) glDeleteShader(vs);
        if (fs) glDeleteShader(fs);
        return 0;
    }
    GLuint p = glCreateProgram();
    glAttachShader(p, vs);
    glAttachShader(p, fs);
    glLinkProgram(p);
    GLint ok = 0;
    glGetProgramiv(p, GL_LINK_STATUS, &ok);
    if (!ok) {
        char buf[1024];
        glGetProgramInfoLog(p, sizeof(buf), nullptr, buf);
        LOGE("Program link failed: %s", buf);
        glDeleteProgram(p);
        p = 0;
    }
    glDeleteShader(vs);
    glDeleteShader(fs);
    return p;
}

struct GlMesh {
    GLuint vao = 0;
    GLuint vbo = 0;
    GLuint ibo = 0;
    GLsizei indexCount = 0;
};

static GlMesh buildMesh(const std::vector<float>& verts, const std::vector<uint32_t>& indices) {
    GlMesh m;
    glGenVertexArrays(1, &m.vao);
    glGenBuffers(1, &m.vbo);
    glGenBuffers(1, &m.ibo);

    glBindVertexArray(m.vao);
    glBindBuffer(GL_ARRAY_BUFFER, m.vbo);
    glBufferData(GL_ARRAY_BUFFER, verts.size() * sizeof(float), verts.data(), GL_STATIC_DRAW);

    glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, m.ibo);
    glBufferData(GL_ELEMENT_ARRAY_BUFFER, indices.size() * sizeof(uint32_t), indices.data(), GL_STATIC_DRAW);

    glEnableVertexAttribArray(0);
    glVertexAttribPointer(0, 3, GL_FLOAT, GL_FALSE, 5 * sizeof(float), reinterpret_cast<void*>(0));
    glEnableVertexAttribArray(1);
    glVertexAttribPointer(1, 2, GL_FLOAT, GL_FALSE, 5 * sizeof(float), reinterpret_cast<void*>(3 * sizeof(float)));

    glBindVertexArray(0);
    m.indexCount = static_cast<GLsizei>(indices.size());
    return m;
}

static void destroyMesh(GlMesh& m) {
    if (m.ibo) glDeleteBuffers(1, &m.ibo);
    if (m.vbo) glDeleteBuffers(1, &m.vbo);
    if (m.vao) glDeleteVertexArrays(1, &m.vao);
    m = {};
}

static GlMesh createHemisphereMesh(int segU, int segV, float radius) {
    std::vector<float> verts;
    std::vector<uint32_t> indices;
    verts.reserve((segU + 1) * (segV + 1) * 5);
    indices.reserve(segU * segV * 6);

    for (int iv = 0; iv <= segV; ++iv) {
        float v = static_cast<float>(iv) / static_cast<float>(segV);
        float phi = (v - 0.5f) * kPi;
        float cosPhi = std::cos(phi);
        float sinPhi = std::sin(phi);
        for (int iu = 0; iu <= segU; ++iu) {
            float u = static_cast<float>(iu) / static_cast<float>(segU);
            float theta = (u - 0.5f) * kPi;
            float x = radius * cosPhi * std::sin(theta);
            float y = radius * sinPhi;
            float z = -radius * cosPhi * std::cos(theta);
            verts.push_back(x);
            verts.push_back(y);
            verts.push_back(z);
            verts.push_back(u);
            verts.push_back(v);
        }
    }

    int stride = segU + 1;
    for (int iv = 0; iv < segV; ++iv) {
        for (int iu = 0; iu < segU; ++iu) {
            uint32_t i0 = iv * stride + iu;
            uint32_t i1 = i0 + 1;
            uint32_t i2 = i0 + stride;
            uint32_t i3 = i2 + 1;
            indices.push_back(i0);
            indices.push_back(i1);
            indices.push_back(i2);
            indices.push_back(i1);
            indices.push_back(i3);
            indices.push_back(i2);
        }
    }
    return buildMesh(verts, indices);
}

static GlMesh createSphereMesh(int segU, int segV, float radius) {
    std::vector<float> verts;
    std::vector<uint32_t> indices;
    verts.reserve((segU + 1) * (segV + 1) * 5);
    indices.reserve(segU * segV * 6);

    for (int iv = 0; iv <= segV; ++iv) {
        float v = static_cast<float>(iv) / static_cast<float>(segV);
        float phi = (v - 0.5f) * kPi;
        float cosPhi = std::cos(phi);
        float sinPhi = std::sin(phi);
        for (int iu = 0; iu <= segU; ++iu) {
            float u = static_cast<float>(iu) / static_cast<float>(segU);
            float theta = (u - 0.5f) * 2.0f * kPi;
            float x = radius * cosPhi * std::sin(theta);
            float y = radius * sinPhi;
            float z = -radius * cosPhi * std::cos(theta);
            verts.push_back(x);
            verts.push_back(y);
            verts.push_back(z);
            verts.push_back(u);
            verts.push_back(v);
        }
    }

    int stride = segU + 1;
    for (int iv = 0; iv < segV; ++iv) {
        for (int iu = 0; iu < segU; ++iu) {
            uint32_t i0 = iv * stride + iu;
            uint32_t i1 = i0 + 1;
            uint32_t i2 = i0 + stride;
            uint32_t i3 = i2 + 1;
            indices.push_back(i0);
            indices.push_back(i1);
            indices.push_back(i2);
            indices.push_back(i1);
            indices.push_back(i3);
            indices.push_back(i2);
        }
    }
    return buildMesh(verts, indices);
}

static GlMesh createFlatScreenMesh(float width, float height, float distance) {
    float hw = width * 0.5f;
    float hh = height * 0.5f;
    std::vector<float> verts = {
        -hw, -hh, -distance, 0.0f, 0.0f,
         hw, -hh, -distance, 1.0f, 0.0f,
         hw,  hh, -distance, 1.0f, 1.0f,
        -hw,  hh, -distance, 0.0f, 1.0f,
    };
    std::vector<uint32_t> indices = {0, 1, 2, 0, 2, 3};
    return buildMesh(verts, indices);
}

static void uploadFlippedRgba(
    GLuint tex,
    const std::vector<uint8_t>& src,
    int32_t w,
    int32_t h,
    int32_t maxW,
    int32_t maxH) {
    int32_t uploadW = std::min(w, maxW);
    int32_t uploadH = std::min(h, maxH);
    size_t srcRowBytes = static_cast<size_t>(w) * 4;
    size_t dstRowBytes = static_cast<size_t>(uploadW) * 4;
    std::vector<uint8_t> flipped(static_cast<size_t>(uploadH) * dstRowBytes);
    for (int32_t y = 0; y < uploadH; ++y) {
        std::memcpy(
            flipped.data() + static_cast<size_t>(y) * dstRowBytes,
            src.data() + static_cast<size_t>(h - 1 - y) * srcRowBytes,
            dstRowBytes);
    }

    glBindTexture(GL_TEXTURE_2D, tex);
    glPixelStorei(GL_UNPACK_ALIGNMENT, 4);
    glTexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, uploadW, uploadH, GL_RGBA, GL_UNSIGNED_BYTE, flipped.data());
    glBindTexture(GL_TEXTURE_2D, 0);
}

constexpr const char* kVertexShaderSrc = R"(#version 300 es
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec2 aUv;
uniform mat4 uMvp;
out vec2 vUv;
out vec3 vLocalDir;
void main() {
    gl_Position = uMvp * vec4(aPos, 1.0);
    vUv = aUv;
    vLocalDir = normalize(aPos);
}
)";

constexpr const char* kFragmentShaderSrc = R"(#version 300 es
#extension GL_OES_EGL_image_external_essl3 : require
precision mediump float;
in vec2 vUv;
in vec3 vLocalDir;
uniform samplerExternalOES uVideoTex;
uniform mat4 uTexMatrix;
uniform int uEye;
uniform int uProjectionType;
uniform int uStereoMode;
uniform float uFisheyeFovDeg;
uniform int uLinearizeSrgb;
out vec4 fragColor;
void main() {
    vec2 uv;
    if (uProjectionType >= 2 && uProjectionType <= 4) {
        vec3 d = normalize(vLocalDir);
        float alpha = acos(clamp(-d.z, -1.0, 1.0));
        float halfFov = radians(uFisheyeFovDeg * 0.5);
        float r = alpha / halfFov;
        if (r > 1.0) {
            fragColor = vec4(0.0, 0.0, 0.0, 1.0);
            return;
        }
        float xyLen = length(d.xy);
        vec2 dir2d = (xyLen > 1e-5) ? (d.xy / xyLen) : vec2(0.0, 0.0);
        uv = vec2(0.5 + 0.5 * r * dir2d.x, 0.5 + 0.5 * r * dir2d.y);
    } else {
        uv = vUv;
    }

    if (uStereoMode == 0) {
        uv.x = (uEye == 0) ? (uv.x * 0.5) : (0.5 + uv.x * 0.5);
    } else if (uStereoMode == 1) {
        uv.x = (uEye == 0) ? (0.5 + uv.x * 0.5) : (uv.x * 0.5);
    } else if (uStereoMode == 2) {
        uv.y = (uEye == 0) ? (0.5 + uv.y * 0.5) : (uv.y * 0.5);
    }

    vec2 finalUv = (uTexMatrix * vec4(uv, 0.0, 1.0)).xy;
    vec4 c = texture(uVideoTex, finalUv);
    if (uLinearizeSrgb == 1) {
        c.rgb = pow(max(c.rgb, vec3(0.0)), vec3(2.2));
    }
    fragColor = c;
}
)";

constexpr const char* kLaserVertexShaderSrc = R"(#version 300 es
layout(location = 0) in vec3 aPos;
uniform mat4 uVp;
void main() {
    gl_Position = uVp * vec4(aPos, 1.0);
}
)";

constexpr const char* kLaserFragmentShaderSrc = R"(#version 300 es
precision mediump float;
uniform vec4 uColor;
out vec4 fragColor;
void main() {
    fragColor = uColor;
}
)";

struct SwapchainState {
    XrSwapchain handle = XR_NULL_HANDLE;
    int32_t width = 0;
    int32_t height = 0;
    std::vector<XrSwapchainImageOpenGLESKHR> images;
};

struct VrEngine {
    JavaVM* vm = nullptr;
    jobject activityRef = nullptr;
    jmethodID midOnVideoSurfacesReady = nullptr;
    jmethodID midUpdateVideoFrame = nullptr;
    jmethodID midOnVrAction = nullptr;
    jmethodID midOnVrPointer = nullptr;

    std::atomic<bool> stopRequested{false};
    std::thread renderThread;

    // Extension availability
    bool extAndroidSurfaceSwapchain = false;
    bool extEquirect2 = false;
    bool extLayerSettings = false;
    bool extAutoLayerFilter = false;
    bool extImageLayout = false;
    bool extPerfSettings = false;
    bool extSwapchainUpdateState = false;
    bool extAndroidSurfaceDims = false;
    bool extHandTracking = false;
    bool extHandTrackingAim = false;
    PFN_xrPerfSettingsSetPerformanceLevelEXT pfnSetPerfLevel = nullptr;
    PFN_xrUpdateSwapchainFB pfnUpdateSwapchain = nullptr;
    PFN_xrGetSwapchainStateFB pfnGetSwapchainState = nullptr;
    PFN_xrCreateHandTrackerEXT pfnCreateHandTracker = nullptr;
    PFN_xrDestroyHandTrackerEXT pfnDestroyHandTracker = nullptr;
    PFN_xrLocateHandJointsEXT pfnLocateHandJoints = nullptr;
    XrHandTrackerEXT rightHandTracker = XR_NULL_HANDLE;

    // Display configuration
    std::atomic<int> projectionType{0};
    std::atomic<int> stereoMode{0};
    std::atomic<float> subDistanceM{3.5f};
    std::atomic<float> subPitchDeg{-18.0f};
    std::atomic<bool> headFollow{false};
    std::atomic<int> qualityFilter{3};
    std::atomic<int> subEyeMode{0};
    std::atomic<bool> recenterRequested{false};
    std::atomic<bool> oscVisible{true};
    std::atomic<bool> oscAnchorRequested{true};
    std::atomic<bool> directVideoReady{false};
    std::atomic<float> videoAspect{16.0f / 9.0f};
    std::atomic<int32_t> pendingDirectW{0};
    std::atomic<int32_t> pendingDirectH{0};
    int32_t directSurfW = kDirectVideoW;
    int32_t directSurfH = kDirectVideoH;
    int32_t lastAttemptedDirectW = 0;
    int32_t lastAttemptedDirectH = 0;
    int lastLoggedProj = -1;
    int lastLoggedStereo = -1;
    int lastLoggedDirect = -1;
    int lastLoggedFilter = -1;
    uint64_t lastLoggedLayerFlags = UINT64_MAX;
    int32_t lastLoggedSurfW = -1;
    int32_t lastLoggedSurfH = -1;

    // Screen anchor
    float yawOffset = 0.0f;
    float pitchOffset = 0.0f;
    float oscYaw = 0.0f;
    float oscPitch = 0.0f;
    XrPosef lastMidPose{{0.0f, 0.0f, 0.0f, 1.0f}, {0.0f, 0.0f, 0.0f}};
    bool hasValidPose = false;

    // Right controller / hand aim & drag state
    XrPosef rightAimPose{{0.0f, 0.0f, 0.0f, 1.0f}, {0.0f, 0.0f, 0.0f}};
    bool hasRightAimPose = false;
    bool hasControllerAimPose = false;
    bool usingHandInput = false;
    enum class HandPinchMode { None, IndexPending, IndexOsc, IndexClosed, Middle };
    HandPinchMode handPinchMode = HandPinchMode::None;
    bool handIndexRaw = false;
    bool handMiddleRaw = false;
    bool handIndexFlickFired = false;
    bool handMiddleDragActive = false;
    Vec3 handIndexStartPos{0.0f, 0.0f, 0.0f};
    float handIndexMaxDist = 0.0f;
    Vec3 handMiddleStartPos{0.0f, 0.0f, 0.0f};
    std::chrono::steady_clock::time_point handPendingStartTime{};
    std::chrono::steady_clock::time_point handCooldownUntil{};
    bool isDraggingScreen = false;
    float dragStartHandYaw = 0.0f;
    float dragStartHandPitch = 0.0f;
    float dragStartYawOffset = 0.0f;
    float dragStartPitchOffset = 0.0f;

    // Pointer throttle state
    bool lastPtrHit = false;
    float lastPtrU = -1.0f;
    float lastPtrV = -1.0f;
    bool prevTriggerDown = false;

    // Subtitle quad buffer
    std::mutex subMutex;
    std::vector<uint8_t> subPixels;
    int32_t subW = 0;
    int32_t subH = 0;
    bool subDirty = false;
    bool subHasContent = false;
    std::atomic<bool> subVisible{false};

    // OSC quad buffer
    std::mutex oscMutex;
    std::vector<uint8_t> oscPixels;
    int32_t oscW = 0;
    int32_t oscH = 0;
    bool oscDirty = false;
    bool oscHasContent = false;

    // Transient hand-gesture toast quad buffer
    std::mutex toastMutex;
    std::vector<uint8_t> toastPixels;
    int32_t toastW = 0;
    int32_t toastH = 0;
    bool toastDirty = false;
    bool toastHasContent = false;
    std::atomic<bool> toastVisible{false};

    // EGL
    EGLDisplay eglDisplay = EGL_NO_DISPLAY;
    EGLConfig eglConfig = nullptr;
    EGLContext eglContext = EGL_NO_CONTEXT;
    EGLSurface eglSurface = EGL_NO_SURFACE;

    // GL
    GLuint program = 0;
    GLint locMvp = -1;
    GLint locTexMatrix = -1;
    GLint locEye = -1;
    GLint locProjectionType = -1;
    GLint locStereoMode = -1;
    GLint locFisheyeFovDeg = -1;
    GLint locLinearizeSrgb = -1;
    GLint locVideoTex = -1;
    bool eyeSwapchainIsSrgb = false;
    GLuint videoTexId = 0;
    GLuint eyeFbo = 0;
    GlMesh hemiMesh;
    GlMesh sphereMesh;
    GlMesh flatMesh;
    bool hasVideoFrame = false;

    // Laser shader & dynamic buffer
    GLuint laserProgram = 0;
    GLint locLaserVp = -1;
    GLint locLaserColor = -1;
    GLuint laserVao = 0;
    GLuint laserVbo = 0;
    GLuint laserIbo = 0;

    // OpenXR
    XrInstance instance = XR_NULL_HANDLE;
    XrSystemId systemId = XR_NULL_SYSTEM_ID;
    XrSession session = XR_NULL_HANDLE;
    XrSpace localSpace = XR_NULL_HANDLE;
    XrSpace viewSpace = XR_NULL_HANDLE;
    XrSpace rightAimSpace = XR_NULL_HANDLE;
    XrSessionState sessionState = XR_SESSION_STATE_UNKNOWN;
    bool sessionRunning = false;
    bool exitRequestedByXr = false;
    bool loggedEndFrameErr = false;

    std::vector<XrViewConfigurationView> viewConfigs;
    std::vector<SwapchainState> eyeSwapchains;
    SwapchainState subSwapchain;
    SwapchainState oscSwapchain;
    SwapchainState toastSwapchain;

    // Direct compositor Android Surface swapchain (no acquire/release allowed!)
    XrSwapchain directVideoSwapchain = XR_NULL_HANDLE;
    jobject directSurfaceRef = nullptr;

    // Actions
    XrActionSet actionSet = XR_NULL_HANDLE;
    XrAction actPlayPause = XR_NULL_HANDLE;
    XrAction actExit = XR_NULL_HANDLE;
    XrAction actCycleMode = XR_NULL_HANDLE;
    XrAction actRecenter = XR_NULL_HANDLE;
    XrAction actRightStickClick = XR_NULL_HANDLE;
    XrAction actLeftStickClick = XR_NULL_HANDLE;
    XrAction actLeftStick = XR_NULL_HANDLE;
    XrAction actRightStick = XR_NULL_HANDLE;
    XrAction actLeftGrip = XR_NULL_HANDLE;
    XrAction actRightGrip = XR_NULL_HANDLE;
    XrAction actRightTrigger = XR_NULL_HANDLE;
    XrAction actRightAimPose = XR_NULL_HANDLE;

    // Edge/repeat trackers
    std::chrono::steady_clock::time_point lastRightSeek{};
    std::chrono::steady_clock::time_point lastLeftSeek{};
    std::chrono::steady_clock::time_point lastFrameTime{};
    bool prevLeftGrip = false;

    bool initEgl() {
        eglDisplay = eglGetDisplay(EGL_DEFAULT_DISPLAY);
        if (eglDisplay == EGL_NO_DISPLAY) return false;
        if (!eglInitialize(eglDisplay, nullptr, nullptr)) return false;

        const EGLint configAttribs[] = {
            EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT,
            EGL_SURFACE_TYPE, EGL_PBUFFER_BIT,
            EGL_RED_SIZE, 8,
            EGL_GREEN_SIZE, 8,
            EGL_BLUE_SIZE, 8,
            EGL_ALPHA_SIZE, 8,
            EGL_DEPTH_SIZE, 0,
            EGL_STENCIL_SIZE, 0,
            EGL_SAMPLE_BUFFERS, 0,
            EGL_NONE,
        };
        EGLint numConfigs = 0;
        if (!eglChooseConfig(eglDisplay, configAttribs, &eglConfig, 1, &numConfigs) || numConfigs < 1) {
            return false;
        }
        const EGLint ctxAttribs[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
        eglContext = eglCreateContext(eglDisplay, eglConfig, EGL_NO_CONTEXT, ctxAttribs);
        if (eglContext == EGL_NO_CONTEXT) return false;

        const EGLint pbufAttribs[] = {EGL_WIDTH, 16, EGL_HEIGHT, 16, EGL_NONE};
        eglSurface = eglCreatePbufferSurface(eglDisplay, eglConfig, pbufAttribs);
        if (eglSurface == EGL_NO_SURFACE) return false;

        if (!eglMakeCurrent(eglDisplay, eglSurface, eglSurface, eglContext)) return false;
        LOGI("EGL ES3 initialized");
        return true;
    }

    bool initGl() {
        program = linkProgram(kVertexShaderSrc, kFragmentShaderSrc);
        if (!program) return false;
        locMvp = glGetUniformLocation(program, "uMvp");
        locTexMatrix = glGetUniformLocation(program, "uTexMatrix");
        locEye = glGetUniformLocation(program, "uEye");
        locProjectionType = glGetUniformLocation(program, "uProjectionType");
        locStereoMode = glGetUniformLocation(program, "uStereoMode");
        locFisheyeFovDeg = glGetUniformLocation(program, "uFisheyeFovDeg");
        locLinearizeSrgb = glGetUniformLocation(program, "uLinearizeSrgb");
        locVideoTex = glGetUniformLocation(program, "uVideoTex");

        laserProgram = linkProgram(kLaserVertexShaderSrc, kLaserFragmentShaderSrc);
        if (!laserProgram) return false;
        locLaserVp = glGetUniformLocation(laserProgram, "uVp");
        locLaserColor = glGetUniformLocation(laserProgram, "uColor");

        glGenVertexArrays(1, &laserVao);
        glGenBuffers(1, &laserVbo);
        glGenBuffers(1, &laserIbo);
        const uint16_t laserIndices[12] = {0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7};
        glBindVertexArray(laserVao);
        glBindBuffer(GL_ARRAY_BUFFER, laserVbo);
        glBufferData(GL_ARRAY_BUFFER, 8 * 3 * sizeof(float), nullptr, GL_DYNAMIC_DRAW);
        glBindBuffer(GL_ELEMENT_ARRAY_BUFFER, laserIbo);
        glBufferData(GL_ELEMENT_ARRAY_BUFFER, sizeof(laserIndices), laserIndices, GL_STATIC_DRAW);
        glEnableVertexAttribArray(0);
        glVertexAttribPointer(0, 3, GL_FLOAT, GL_FALSE, 3 * sizeof(float), reinterpret_cast<void*>(0));
        glBindVertexArray(0);

        glGenTextures(1, &videoTexId);
        glBindTexture(GL_TEXTURE_EXTERNAL_OES, videoTexId);
        glTexParameteri(GL_TEXTURE_EXTERNAL_OES, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_EXTERNAL_OES, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        glTexParameteri(GL_TEXTURE_EXTERNAL_OES, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        glTexParameteri(GL_TEXTURE_EXTERNAL_OES, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        glBindTexture(GL_TEXTURE_EXTERNAL_OES, 0);

        glGenFramebuffers(1, &eyeFbo);
        hemiMesh = createHemisphereMesh(64, 32, 10.0f);
        sphereMesh = createSphereMesh(72, 36, 10.0f);
        flatMesh = createFlatScreenMesh(3.6f, 2.025f, 3.0f);
        return true;
    }

    bool initOpenXr(JNIEnv* env) {
        PFN_xrInitializeLoaderKHR xrInitializeLoaderKHR = nullptr;
        if (XR_FAILED(xrGetInstanceProcAddr(
                XR_NULL_HANDLE,
                "xrInitializeLoaderKHR",
                reinterpret_cast<PFN_xrVoidFunction*>(&xrInitializeLoaderKHR))) ||
            !xrInitializeLoaderKHR) {
            LOGE("xrInitializeLoaderKHR unavailable");
            return false;
        }

        XrLoaderInitInfoAndroidKHR loaderInfo{XR_TYPE_LOADER_INIT_INFO_ANDROID_KHR};
        loaderInfo.applicationVM = vm;
        loaderInfo.applicationContext = activityRef;
        if (XR_FAILED(xrInitializeLoaderKHR(reinterpret_cast<XrLoaderInitInfoBaseHeaderKHR*>(&loaderInfo)))) {
            LOGE("xrInitializeLoaderKHR failed");
            return false;
        }

        uint32_t extCount = 0;
        xrEnumerateInstanceExtensionProperties(nullptr, 0, &extCount, nullptr);
        std::vector<XrExtensionProperties> availableExts(extCount, {XR_TYPE_EXTENSION_PROPERTIES});
        xrEnumerateInstanceExtensionProperties(nullptr, extCount, &extCount, availableExts.data());

        std::vector<const char*> extensions = {
            XR_KHR_ANDROID_CREATE_INSTANCE_EXTENSION_NAME,
            XR_KHR_OPENGL_ES_ENABLE_EXTENSION_NAME,
        };
        extAndroidSurfaceSwapchain = hasExtension(availableExts, XR_KHR_ANDROID_SURFACE_SWAPCHAIN_EXTENSION_NAME);
        extEquirect2 = hasExtension(availableExts, XR_KHR_COMPOSITION_LAYER_EQUIRECT2_EXTENSION_NAME);
        extLayerSettings = hasExtension(availableExts, XR_FB_COMPOSITION_LAYER_SETTINGS_EXTENSION_NAME);
        extAutoLayerFilter = extLayerSettings && hasExtension(availableExts, XR_META_AUTOMATIC_LAYER_FILTER_EXTENSION_NAME);
        extImageLayout = hasExtension(availableExts, XR_FB_COMPOSITION_LAYER_IMAGE_LAYOUT_EXTENSION_NAME);
        extPerfSettings = hasExtension(availableExts, XR_EXT_PERFORMANCE_SETTINGS_EXTENSION_NAME);
        extSwapchainUpdateState = hasExtension(availableExts, XR_FB_SWAPCHAIN_UPDATE_STATE_EXTENSION_NAME);
        extAndroidSurfaceDims = extSwapchainUpdateState &&
            hasExtension(availableExts, XR_FB_SWAPCHAIN_UPDATE_STATE_ANDROID_SURFACE_EXTENSION_NAME);
        extHandTracking = hasExtension(availableExts, XR_EXT_HAND_TRACKING_EXTENSION_NAME);
        extHandTrackingAim = extHandTracking && hasExtension(availableExts, XR_FB_HAND_TRACKING_AIM_EXTENSION_NAME);

        if (extAndroidSurfaceSwapchain) extensions.push_back(XR_KHR_ANDROID_SURFACE_SWAPCHAIN_EXTENSION_NAME);
        if (extEquirect2) extensions.push_back(XR_KHR_COMPOSITION_LAYER_EQUIRECT2_EXTENSION_NAME);
        if (extLayerSettings) extensions.push_back(XR_FB_COMPOSITION_LAYER_SETTINGS_EXTENSION_NAME);
        if (extAutoLayerFilter) extensions.push_back(XR_META_AUTOMATIC_LAYER_FILTER_EXTENSION_NAME);
        if (extImageLayout) extensions.push_back(XR_FB_COMPOSITION_LAYER_IMAGE_LAYOUT_EXTENSION_NAME);
        if (extPerfSettings) extensions.push_back(XR_EXT_PERFORMANCE_SETTINGS_EXTENSION_NAME);
        if (extSwapchainUpdateState) extensions.push_back(XR_FB_SWAPCHAIN_UPDATE_STATE_EXTENSION_NAME);
        if (extAndroidSurfaceDims) extensions.push_back(XR_FB_SWAPCHAIN_UPDATE_STATE_ANDROID_SURFACE_EXTENSION_NAME);
        if (extHandTracking) extensions.push_back(XR_EXT_HAND_TRACKING_EXTENSION_NAME);
        if (extHandTrackingAim) extensions.push_back(XR_FB_HAND_TRACKING_AIM_EXTENSION_NAME);

        LOGI("OpenXR extensions: androidSurface=%d equirect2=%d layerSettings=%d autoLayerFilter=%d imageLayout=%d perfSettings=%d swapchainUpdate=%d surfaceDims=%d handTracking=%d handTrackingAim=%d",
             extAndroidSurfaceSwapchain ? 1 : 0,
             extEquirect2 ? 1 : 0,
             extLayerSettings ? 1 : 0,
             extAutoLayerFilter ? 1 : 0,
             extImageLayout ? 1 : 0,
             extPerfSettings ? 1 : 0,
             extSwapchainUpdateState ? 1 : 0,
             extAndroidSurfaceDims ? 1 : 0,
             extHandTracking ? 1 : 0,
             extHandTrackingAim ? 1 : 0);

        XrInstanceCreateInfoAndroidKHR androidInfo{XR_TYPE_INSTANCE_CREATE_INFO_ANDROID_KHR};
        androidInfo.applicationVM = vm;
        androidInfo.applicationActivity = activityRef;

        XrInstanceCreateInfo instInfo{XR_TYPE_INSTANCE_CREATE_INFO};
        instInfo.next = &androidInfo;
        std::strncpy(instInfo.applicationInfo.applicationName, "SnapSubPlayer VR", XR_MAX_APPLICATION_NAME_SIZE - 1);
        instInfo.applicationInfo.applicationVersion = 3;
        std::strncpy(instInfo.applicationInfo.engineName, "SnapSubXR", XR_MAX_ENGINE_NAME_SIZE - 1);
        instInfo.applicationInfo.engineVersion = 3;
        instInfo.applicationInfo.apiVersion = XR_MAKE_VERSION(1, 0, 34);
        instInfo.enabledExtensionCount = static_cast<uint32_t>(extensions.size());
        instInfo.enabledExtensionNames = extensions.data();

        XrResult res = xrCreateInstance(&instInfo, &instance);
        if (XR_FAILED(res)) {
            LOGE("xrCreateInstance failed: %d", res);
            return false;
        }

        XrSystemGetInfo sysInfo{XR_TYPE_SYSTEM_GET_INFO};
        sysInfo.formFactor = XR_FORM_FACTOR_HEAD_MOUNTED_DISPLAY;
        if (XR_FAILED(xrGetSystem(instance, &sysInfo, &systemId))) {
            LOGE("xrGetSystem failed");
            return false;
        }

        bool systemSupportsHandTracking = false;
        if (extHandTracking) {
            XrSystemHandTrackingPropertiesEXT htProps{XR_TYPE_SYSTEM_HAND_TRACKING_PROPERTIES_EXT};
            XrSystemProperties sysProps{XR_TYPE_SYSTEM_PROPERTIES};
            sysProps.next = &htProps;
            if (XR_SUCCEEDED(xrGetSystemProperties(instance, systemId, &sysProps))) {
                systemSupportsHandTracking = (htProps.supportsHandTracking == XR_TRUE);
            }
            LOGI("System hand tracking support: %d", systemSupportsHandTracking ? 1 : 0);
        }

        PFN_xrGetOpenGLESGraphicsRequirementsKHR pfnGetReqs = nullptr;
        if (XR_FAILED(xrGetInstanceProcAddr(
                instance,
                "xrGetOpenGLESGraphicsRequirementsKHR",
                reinterpret_cast<PFN_xrVoidFunction*>(&pfnGetReqs))) ||
            !pfnGetReqs) {
            LOGE("xrGetOpenGLESGraphicsRequirementsKHR unavailable");
            return false;
        }
        XrGraphicsRequirementsOpenGLESKHR reqs{XR_TYPE_GRAPHICS_REQUIREMENTS_OPENGL_ES_KHR};
        if (XR_FAILED(pfnGetReqs(instance, systemId, &reqs))) {
            LOGE("xrGetOpenGLESGraphicsRequirementsKHR failed");
            return false;
        }

        XrGraphicsBindingOpenGLESAndroidKHR binding{XR_TYPE_GRAPHICS_BINDING_OPENGL_ES_ANDROID_KHR};
        binding.display = eglDisplay;
        binding.config = eglConfig;
        binding.context = eglContext;

        XrSessionCreateInfo sessInfo{XR_TYPE_SESSION_CREATE_INFO};
        sessInfo.next = &binding;
        sessInfo.systemId = systemId;
        if (XR_FAILED(xrCreateSession(instance, &sessInfo, &session))) {
            LOGE("xrCreateSession failed");
            return false;
        }

        XrReferenceSpaceCreateInfo spaceInfo{XR_TYPE_REFERENCE_SPACE_CREATE_INFO};
        spaceInfo.poseInReferenceSpace = {{0.0f, 0.0f, 0.0f, 1.0f}, {0.0f, 0.0f, 0.0f}};
        spaceInfo.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_LOCAL;
        if (XR_FAILED(xrCreateReferenceSpace(session, &spaceInfo, &localSpace))) return false;
        spaceInfo.referenceSpaceType = XR_REFERENCE_SPACE_TYPE_VIEW;
        if (XR_FAILED(xrCreateReferenceSpace(session, &spaceInfo, &viewSpace))) return false;

        if (extPerfSettings) {
            if (XR_FAILED(xrGetInstanceProcAddr(
                    instance,
                    "xrPerfSettingsSetPerformanceLevelEXT",
                    reinterpret_cast<PFN_xrVoidFunction*>(&pfnSetPerfLevel)))) {
                pfnSetPerfLevel = nullptr;
            }
        }

        if (extAndroidSurfaceDims) {
            xrGetInstanceProcAddr(
                instance,
                "xrUpdateSwapchainFB",
                reinterpret_cast<PFN_xrVoidFunction*>(&pfnUpdateSwapchain));
            xrGetInstanceProcAddr(
                instance,
                "xrGetSwapchainStateFB",
                reinterpret_cast<PFN_xrVoidFunction*>(&pfnGetSwapchainState));
            LOGI("Swapchain state procs: update=%d get=%d",
                 pfnUpdateSwapchain ? 1 : 0,
                 pfnGetSwapchainState ? 1 : 0);
        }

        if (extHandTracking && systemSupportsHandTracking) {
            xrGetInstanceProcAddr(
                instance,
                "xrCreateHandTrackerEXT",
                reinterpret_cast<PFN_xrVoidFunction*>(&pfnCreateHandTracker));
            xrGetInstanceProcAddr(
                instance,
                "xrDestroyHandTrackerEXT",
                reinterpret_cast<PFN_xrVoidFunction*>(&pfnDestroyHandTracker));
            xrGetInstanceProcAddr(
                instance,
                "xrLocateHandJointsEXT",
                reinterpret_cast<PFN_xrVoidFunction*>(&pfnLocateHandJoints));
            if (pfnCreateHandTracker && pfnDestroyHandTracker && pfnLocateHandJoints) {
                XrHandTrackerCreateInfoEXT htInfo{XR_TYPE_HAND_TRACKER_CREATE_INFO_EXT};
                htInfo.hand = XR_HAND_RIGHT_EXT;
                htInfo.handJointSet = XR_HAND_JOINT_SET_DEFAULT_EXT;
                XrResult htRes = pfnCreateHandTracker(session, &htInfo, &rightHandTracker);
                if (XR_SUCCEEDED(htRes) && rightHandTracker != XR_NULL_HANDLE) {
                    LOGI("Right hand tracker created");
                } else {
                    LOGW("xrCreateHandTrackerEXT failed: %d", htRes);
                    rightHandTracker = XR_NULL_HANDLE;
                }
            } else {
                LOGW("Hand tracking function pointers unavailable");
            }
        }

        if (!createSwapchains(env)) return false;
        if (!createActions()) return false;

        LOGI("OpenXR initialized (eye=%dx%d, directSurface=%d)",
             eyeSwapchains[0].width,
             eyeSwapchains[0].height,
             directVideoSwapchain != XR_NULL_HANDLE ? 1 : 0);
        return true;
    }

    int64_t chooseSwapchainFormat() {
        uint32_t count = 0;
        xrEnumerateSwapchainFormats(session, 0, &count, nullptr);
        std::vector<int64_t> formats(count);
        xrEnumerateSwapchainFormats(session, count, &count, formats.data());
        for (int64_t f : formats) {
            if (f == GL_SRGB8_ALPHA8) return f;
        }
        for (int64_t f : formats) {
            if (f == GL_RGBA8) return f;
        }
        return formats.empty() ? GL_RGBA8 : formats[0];
    }

    bool createSwapchainHelper(SwapchainState& sc, int32_t width, int32_t height, int64_t format, XrSwapchainUsageFlags usage) {
        XrSwapchainCreateInfo info{XR_TYPE_SWAPCHAIN_CREATE_INFO};
        info.usageFlags = usage;
        info.format = format;
        info.sampleCount = 1;
        info.width = width;
        info.height = height;
        info.faceCount = 1;
        info.arraySize = 1;
        info.mipCount = 1;
        if (XR_FAILED(xrCreateSwapchain(session, &info, &sc.handle))) {
            LOGE("xrCreateSwapchain (%dx%d) failed", width, height);
            return false;
        }
        sc.width = width;
        sc.height = height;
        uint32_t imgCount = 0;
        xrEnumerateSwapchainImages(sc.handle, 0, &imgCount, nullptr);
        sc.images.resize(imgCount, {XR_TYPE_SWAPCHAIN_IMAGE_OPENGL_ES_KHR});
        xrEnumerateSwapchainImages(
            sc.handle,
            imgCount,
            &imgCount,
            reinterpret_cast<XrSwapchainImageBaseHeader*>(sc.images.data()));
        return true;
    }

    bool createSwapchains(JNIEnv* env) {
        uint32_t viewCount = 0;
        xrEnumerateViewConfigurationViews(instance, systemId, XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO, 0, &viewCount, nullptr);
        if (viewCount < 2) return false;
        viewConfigs.resize(viewCount, {XR_TYPE_VIEW_CONFIGURATION_VIEW});
        xrEnumerateViewConfigurationViews(
            instance,
            systemId,
            XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO,
            viewCount,
            &viewCount,
            viewConfigs.data());

        int64_t fmt = chooseSwapchainFormat();
        eyeSwapchainIsSrgb = (fmt == GL_SRGB8_ALPHA8);

        // Upscale GLES eye buffer to ~1.30x (~native Quest 2 panel resolution) for Fisheye sharpness.
        eyeSwapchains.resize(viewCount);
        for (uint32_t i = 0; i < viewCount; ++i) {
            uint32_t recW = viewConfigs[i].recommendedImageRectWidth;
            uint32_t recH = viewConfigs[i].recommendedImageRectHeight;
            uint32_t maxW = viewConfigs[i].maxImageRectWidth;
            uint32_t maxH = viewConfigs[i].maxImageRectHeight;
            int32_t eyeW = static_cast<int32_t>(std::min(maxW, static_cast<uint32_t>(recW * 1.30f))) & ~3;
            int32_t eyeH = static_cast<int32_t>(std::min(maxH, static_cast<uint32_t>(recH * 1.30f))) & ~3;
            if (!createSwapchainHelper(
                    eyeSwapchains[i],
                    eyeW,
                    eyeH,
                    fmt,
                    XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT | XR_SWAPCHAIN_USAGE_SAMPLED_BIT)) {
                return false;
            }
        }
        if (!createSwapchainHelper(
                subSwapchain,
                kSubQuadWidth,
                kSubQuadHeight,
                fmt,
                XR_SWAPCHAIN_USAGE_SAMPLED_BIT | XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT)) {
            return false;
        }
        if (!createSwapchainHelper(
                oscSwapchain,
                kOscQuadWidth,
                kOscQuadHeight,
                fmt,
                XR_SWAPCHAIN_USAGE_SAMPLED_BIT | XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT)) {
            return false;
        }
        if (!createSwapchainHelper(
                toastSwapchain,
                kToastQuadWidth,
                kToastQuadHeight,
                fmt,
                XR_SWAPCHAIN_USAGE_SAMPLED_BIT | XR_SWAPCHAIN_USAGE_COLOR_ATTACHMENT_BIT)) {
            return false;
        }

        // Create direct Android Surface swapchain for single-pass Equirect2 / Flat Quad sampling.
        if (extAndroidSurfaceSwapchain && extEquirect2) {
            PFN_xrCreateSwapchainAndroidSurfaceKHR pfnCreateSurf = nullptr;
            if (XR_SUCCEEDED(xrGetInstanceProcAddr(
                    instance,
                    "xrCreateSwapchainAndroidSurfaceKHR",
                    reinterpret_cast<PFN_xrVoidFunction*>(&pfnCreateSurf))) &&
                pfnCreateSurf) {
                XrSwapchainCreateInfo surfInfo{XR_TYPE_SWAPCHAIN_CREATE_INFO};
                surfInfo.usageFlags = XR_SWAPCHAIN_USAGE_SAMPLED_BIT;
                surfInfo.format = 0;
                surfInfo.sampleCount = 0;
                surfInfo.width = kDirectVideoW;
                surfInfo.height = kDirectVideoH;
                surfInfo.faceCount = 0;
                surfInfo.arraySize = 0;
                surfInfo.mipCount = 0;

                jobject localSurface = nullptr;
                XrResult res = pfnCreateSurf(session, &surfInfo, &directVideoSwapchain, &localSurface);
                if (XR_FAILED(res)) {
                    LOGW("xrCreateSwapchainAndroidSurfaceKHR(0,0,0,0) failed (%d); retrying with (1,1,1,1)", res);
                    surfInfo.sampleCount = 1;
                    surfInfo.faceCount = 1;
                    surfInfo.arraySize = 1;
                    surfInfo.mipCount = 1;
                    res = pfnCreateSurf(session, &surfInfo, &directVideoSwapchain, &localSurface);
                }
                if (XR_SUCCEEDED(res) && directVideoSwapchain != XR_NULL_HANDLE && localSurface != nullptr) {
                    directSurfaceRef = env->NewGlobalRef(localSurface);
                    if (env->GetObjectRefType(localSurface) == JNILocalRefType) {
                        env->DeleteLocalRef(localSurface);
                    }
                    directSurfW = kDirectVideoW;
                    directSurfH = kDirectVideoH;
                    if (pfnGetSwapchainState) {
                        XrSwapchainStateAndroidSurfaceDimensionsFB dims{XR_TYPE_SWAPCHAIN_STATE_ANDROID_SURFACE_DIMENSIONS_FB};
                        XrResult gRes = pfnGetSwapchainState(
                            directVideoSwapchain,
                            reinterpret_cast<XrSwapchainStateBaseHeaderFB*>(&dims));
                        if (XR_SUCCEEDED(gRes) && dims.width > 0 && dims.height > 0) {
                            directSurfW = static_cast<int32_t>(dims.width);
                            directSurfH = static_cast<int32_t>(dims.height);
                        }
                        LOGI("Direct Android Surface created (spec=%d, req=%dx%d, state=%d reported=%ux%u)",
                             surfInfo.sampleCount == 0 ? 1 : 0,
                             kDirectVideoW, kDirectVideoH,
                             gRes, dims.width, dims.height);
                    } else {
                        LOGI("Direct Android Surface swapchain created (spec=%d, %dx%d)",
                             surfInfo.sampleCount == 0 ? 1 : 0,
                             kDirectVideoW, kDirectVideoH);
                    }
                } else {
                    LOGW("xrCreateSwapchainAndroidSurfaceKHR failed (%d); falling back to GLES", res);
                    directVideoSwapchain = XR_NULL_HANDLE;
                }
            }
        }

        return true;
    }

    XrAction createAction(const char* name, const char* locName, XrActionType type) {
        XrActionCreateInfo info{XR_TYPE_ACTION_CREATE_INFO};
        info.actionType = type;
        std::strncpy(info.actionName, name, XR_MAX_ACTION_NAME_SIZE - 1);
        std::strncpy(info.localizedActionName, locName, XR_MAX_LOCALIZED_ACTION_NAME_SIZE - 1);
        XrAction act = XR_NULL_HANDLE;
        if (XR_FAILED(xrCreateAction(actionSet, &info, &act))) {
            LOGE("xrCreateAction(%s) failed", name);
            return XR_NULL_HANDLE;
        }
        return act;
    }

    XrPath strPath(const char* s) {
        XrPath p = XR_NULL_PATH;
        xrStringToPath(instance, s, &p);
        return p;
    }

    bool createActions() {
        XrActionSetCreateInfo setInfo{XR_TYPE_ACTION_SET_CREATE_INFO};
        std::strncpy(setInfo.actionSetName, "snapsub_controls", XR_MAX_ACTION_SET_NAME_SIZE - 1);
        std::strncpy(setInfo.localizedActionSetName, "SnapSubPlayer Controls", XR_MAX_LOCALIZED_ACTION_SET_NAME_SIZE - 1);
        setInfo.priority = 0;
        if (XR_FAILED(xrCreateActionSet(instance, &setInfo, &actionSet))) return false;

        actPlayPause = createAction("play_pause", "Play or Pause", XR_ACTION_TYPE_BOOLEAN_INPUT);
        actExit = createAction("exit_vr", "Exit VR", XR_ACTION_TYPE_BOOLEAN_INPUT);
        actCycleMode = createAction("cycle_mode", "Cycle Projection", XR_ACTION_TYPE_BOOLEAN_INPUT);
        actRecenter = createAction("recenter", "Recenter View", XR_ACTION_TYPE_BOOLEAN_INPUT);
        actRightStickClick = createAction("rstick_click", "Right Stick Click", XR_ACTION_TYPE_BOOLEAN_INPUT);
        actLeftStickClick = createAction("lstick_click", "Left Stick Click", XR_ACTION_TYPE_BOOLEAN_INPUT);
        actLeftStick = createAction("left_stick", "Left Thumbstick", XR_ACTION_TYPE_VECTOR2F_INPUT);
        actRightStick = createAction("right_stick", "Right Thumbstick", XR_ACTION_TYPE_VECTOR2F_INPUT);
        actLeftGrip = createAction("left_grip", "Left Grip", XR_ACTION_TYPE_FLOAT_INPUT);
        actRightGrip = createAction("right_grip", "Right Grip", XR_ACTION_TYPE_FLOAT_INPUT);
        actRightTrigger = createAction("right_trigger", "Right Trigger", XR_ACTION_TYPE_FLOAT_INPUT);
        actRightAimPose = createAction("right_aim_pose", "Right Aim Pose", XR_ACTION_TYPE_POSE_INPUT);

        XrPath profilePath = strPath("/interaction_profiles/oculus/touch_controller");
        std::vector<XrActionSuggestedBinding> bindings = {
            {actPlayPause, strPath("/user/hand/right/input/a/click")},
            {actExit, strPath("/user/hand/right/input/b/click")},
            {actCycleMode, strPath("/user/hand/left/input/x/click")},
            {actRecenter, strPath("/user/hand/left/input/y/click")},
            {actRightStickClick, strPath("/user/hand/right/input/thumbstick/click")},
            {actLeftStickClick, strPath("/user/hand/left/input/thumbstick/click")},
            {actLeftStick, strPath("/user/hand/left/input/thumbstick")},
            {actRightStick, strPath("/user/hand/right/input/thumbstick")},
            {actLeftGrip, strPath("/user/hand/left/input/squeeze/value")},
            {actRightGrip, strPath("/user/hand/right/input/squeeze/value")},
            {actRightTrigger, strPath("/user/hand/right/input/trigger/value")},
            {actRightAimPose, strPath("/user/hand/right/input/aim/pose")},
        };
        XrInteractionProfileSuggestedBinding suggested{XR_TYPE_INTERACTION_PROFILE_SUGGESTED_BINDING};
        suggested.interactionProfile = profilePath;
        suggested.suggestedBindings = bindings.data();
        suggested.countSuggestedBindings = static_cast<uint32_t>(bindings.size());
        if (XR_FAILED(xrSuggestInteractionProfileBindings(instance, &suggested))) {
            LOGW("xrSuggestInteractionProfileBindings failed");
        }

        XrActionSpaceCreateInfo aimSpaceInfo{XR_TYPE_ACTION_SPACE_CREATE_INFO};
        aimSpaceInfo.action = actRightAimPose;
        aimSpaceInfo.poseInActionSpace = {{0.0f, 0.0f, 0.0f, 1.0f}, {0.0f, 0.0f, 0.0f}};
        if (XR_FAILED(xrCreateActionSpace(session, &aimSpaceInfo, &rightAimSpace))) {
            LOGW("xrCreateActionSpace(rightAimSpace) failed");
        }

        XrSessionActionSetsAttachInfo attach{XR_TYPE_SESSION_ACTION_SETS_ATTACH_INFO};
        attach.countActionSets = 1;
        attach.actionSets = &actionSet;
        if (XR_FAILED(xrAttachSessionActionSets(session, &attach))) {
            LOGW("xrAttachSessionActionSets failed");
        }
        return true;
    }

    void recenterToLastPose() {
        if (!hasValidPose) return;
        Quat q{
            lastMidPose.orientation.x,
            lastMidPose.orientation.y,
            lastMidPose.orientation.z,
            lastMidPose.orientation.w,
        };
        extractYawPitch(q, yawOffset, pitchOffset);
        oscYaw = yawOffset;
        oscPitch = pitchOffset;
    }

    void snapOscAnchor() {
        if (!hasValidPose) return;
        Quat q{
            lastMidPose.orientation.x,
            lastMidPose.orientation.y,
            lastMidPose.orientation.z,
            lastMidPose.orientation.w,
        };
        extractYawPitch(q, oscYaw, oscPitch);
    }

    void notifyAction(JNIEnv* env, int code, float value) {
        env->CallVoidMethod(activityRef, midOnVrAction, code, value);
        checkAndClearJniException(env, "onVrAction");
    }

    void notifyPointer(JNIEnv* env, bool hit, float u, float v, bool trigDown, bool trigPressed, bool trigReleased) {
        env->CallVoidMethod(
            activityRef,
            midOnVrPointer,
            hit ? JNI_TRUE : JNI_FALSE,
            u,
            v,
            trigDown ? JNI_TRUE : JNI_FALSE,
            trigPressed ? JNI_TRUE : JNI_FALSE,
            trigReleased ? JNI_TRUE : JNI_FALSE);
        checkAndClearJniException(env, "onVrPointer");
    }

    void pollEvents() {
        XrEventDataBuffer ev{XR_TYPE_EVENT_DATA_BUFFER};
        while (xrPollEvent(instance, &ev) == XR_SUCCESS) {
            if (ev.type == XR_TYPE_EVENT_DATA_SESSION_STATE_CHANGED) {
                auto* sc = reinterpret_cast<XrEventDataSessionStateChanged*>(&ev);
                sessionState = sc->state;
                if (sessionState == XR_SESSION_STATE_READY) {
                    XrSessionBeginInfo bi{XR_TYPE_SESSION_BEGIN_INFO};
                    bi.primaryViewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;
                    if (XR_SUCCEEDED(xrBeginSession(session, &bi))) {
                        sessionRunning = true;
                        recenterRequested.store(true);
                        oscAnchorRequested.store(true);
                        if (pfnSetPerfLevel) {
                            XrResult rGpu = pfnSetPerfLevel(
                                session,
                                XR_PERF_SETTINGS_DOMAIN_GPU_EXT,
                                XR_PERF_SETTINGS_LEVEL_SUSTAINED_HIGH_EXT);
                            XrResult rCpu = pfnSetPerfLevel(
                                session,
                                XR_PERF_SETTINGS_DOMAIN_CPU_EXT,
                                XR_PERF_SETTINGS_LEVEL_SUSTAINED_HIGH_EXT);
                            LOGI("Perf level SUSTAINED_HIGH set (gpu=%d cpu=%d)", rGpu, rCpu);
                        }
                    }
                } else if (sessionState == XR_SESSION_STATE_STOPPING) {
                    xrEndSession(session);
                    sessionRunning = false;
                } else if (sessionState == XR_SESSION_STATE_EXITING ||
                           sessionState == XR_SESSION_STATE_LOSS_PENDING) {
                    sessionRunning = false;
                    exitRequestedByXr = true;
                }
            }
            ev = {XR_TYPE_EVENT_DATA_BUFFER};
        }
    }

    bool boolPressed(XrAction action) {
        XrActionStateGetInfo gi{XR_TYPE_ACTION_STATE_GET_INFO};
        gi.action = action;
        XrActionStateBoolean st{XR_TYPE_ACTION_STATE_BOOLEAN};
        if (XR_SUCCEEDED(xrGetActionStateBoolean(session, &gi, &st))) {
            return st.isActive && st.changedSinceLastSync && st.currentState;
        }
        return false;
    }

    XrVector2f vec2State(XrAction action) {
        XrActionStateGetInfo gi{XR_TYPE_ACTION_STATE_GET_INFO};
        gi.action = action;
        XrActionStateVector2f st{XR_TYPE_ACTION_STATE_VECTOR2F};
        if (XR_SUCCEEDED(xrGetActionStateVector2f(session, &gi, &st)) && st.isActive) {
            return st.currentState;
        }
        return {0.0f, 0.0f};
    }

    float floatState(XrAction action) {
        XrActionStateGetInfo gi{XR_TYPE_ACTION_STATE_GET_INFO};
        gi.action = action;
        XrActionStateFloat st{XR_TYPE_ACTION_STATE_FLOAT};
        if (XR_SUCCEEDED(xrGetActionStateFloat(session, &gi, &st)) && st.isActive) {
            return st.currentState;
        }
        return 0.0f;
    }

    void resetHandPinchState() {
        handPinchMode = HandPinchMode::None;
        handIndexRaw = false;
        handMiddleRaw = false;
        handIndexFlickFired = false;
        handIndexMaxDist = 0.0f;
        if (handMiddleDragActive) {
            handMiddleDragActive = false;
            isDraggingScreen = false;
        }
    }

    void updateRightAimPose(XrTime displayTime) {
        hasRightAimPose = false;
        hasControllerAimPose = false;
        if (rightAimSpace == XR_NULL_HANDLE || sessionState != XR_SESSION_STATE_FOCUSED) return;

        XrActionStateGetInfo gi{XR_TYPE_ACTION_STATE_GET_INFO};
        gi.action = actRightAimPose;
        XrActionStatePose poseState{XR_TYPE_ACTION_STATE_POSE};
        if (XR_FAILED(xrGetActionStatePose(session, &gi, &poseState)) || !poseState.isActive) {
            return;
        }

        XrSpaceLocation loc{XR_TYPE_SPACE_LOCATION};
        if (XR_SUCCEEDED(xrLocateSpace(rightAimSpace, localSpace, displayTime, &loc))) {
            bool oriOk = (loc.locationFlags & XR_SPACE_LOCATION_ORIENTATION_VALID_BIT) != 0;
            bool posOk = (loc.locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT) != 0;
            if (oriOk && posOk) {
                rightAimPose = loc.pose;
                hasRightAimPose = true;
                hasControllerAimPose = true;
            }
        }
    }

    void pollRightHand(JNIEnv* env, XrTime displayTime) {
        if (rightHandTracker == XR_NULL_HANDLE || !pfnLocateHandJoints) {
            usingHandInput = false;
            resetHandPinchState();
            return;
        }

        XrHandJointLocationEXT joints[XR_HAND_JOINT_COUNT_EXT];
        std::memset(joints, 0, sizeof(joints));

        XrHandTrackingAimStateFB aimState{XR_TYPE_HAND_TRACKING_AIM_STATE_FB};
        XrHandJointLocationsEXT locations{XR_TYPE_HAND_JOINT_LOCATIONS_EXT};
        locations.jointCount = XR_HAND_JOINT_COUNT_EXT;
        locations.jointLocations = joints;
        if (extHandTrackingAim) {
            locations.next = &aimState;
        }

        XrHandJointsLocateInfoEXT locateInfo{XR_TYPE_HAND_JOINTS_LOCATE_INFO_EXT};
        locateInfo.baseSpace = localSpace;
        locateInfo.time = displayTime;

        if (XR_FAILED(pfnLocateHandJoints(rightHandTracker, &locateInfo, &locations)) || !locations.isActive) {
            usingHandInput = false;
            resetHandPinchState();
            return;
        }

        usingHandInput = true;

        const bool aimValid = extHandTrackingAim &&
            ((aimState.status & XR_HAND_TRACKING_AIM_VALID_BIT_FB) != 0);
        const bool aimComputed = extHandTrackingAim &&
            ((aimState.status & (XR_HAND_TRACKING_AIM_VALID_BIT_FB | XR_HAND_TRACKING_AIM_COMPUTED_BIT_FB)) != 0);
        const bool systemGesture = extHandTrackingAim &&
            ((aimState.status & XR_HAND_TRACKING_AIM_SYSTEM_GESTURE_BIT_FB) != 0);

        Vec3 handPos{0.0f, 0.0f, 0.0f};
        bool hasHandPos = false;
        const auto& palmLoc = joints[XR_HAND_JOINT_PALM_EXT];
        if ((palmLoc.locationFlags & XR_SPACE_LOCATION_POSITION_VALID_BIT) != 0) {
            handPos = {palmLoc.pose.position.x, palmLoc.pose.position.y, palmLoc.pose.position.z};
            hasHandPos = true;
        } else if (aimValid) {
            handPos = {aimState.aimPose.position.x, aimState.aimPose.position.y, aimState.aimPose.position.z};
            hasHandPos = true;
        }

        if (systemGesture || !aimComputed || !hasHandPos) {
            resetHandPinchState();
            return;
        }

        Quat headQ = hasValidPose
            ? Quat{lastMidPose.orientation.x, lastMidPose.orientation.y, lastMidPose.orientation.z, lastMidPose.orientation.w}
            : Quat{0.0f, 0.0f, 0.0f, 1.0f};
        Vec3 headPos = hasValidPose
            ? Vec3{lastMidPose.position.x, lastMidPose.position.y, lastMidPose.position.z}
            : Vec3{0.0f, 0.0f, 0.0f};
        Vec3 headForward = vecNormalize(quatRotate(headQ, {0.0f, 0.0f, -1.0f}));
        Vec3 headRight = vecNormalize(quatRotate(headQ, {1.0f, 0.0f, 0.0f}));
        Vec3 headUp = vecNormalize(quatRotate(headQ, {0.0f, 1.0f, 0.0f}));

        bool handInActiveZone = true;
        if (hasValidPose) {
            Vec3 rel = vecSub(handPos, headPos);
            float fwd = vecDot(rel, headForward);
            float up = vecDot(rel, headUp);
            float right = vecDot(rel, headRight);
            if (fwd < 0.15f) {
                handInActiveZone = false;
            } else {
                float horiz = std::sqrt(fwd * fwd + right * right);
                float elevDeg = std::atan2(up, std::max(horiz, 1e-4f)) * kRadToDeg;
                float azimDeg = std::atan2(right, fwd) * kRadToDeg;
                handInActiveZone = (elevDeg >= -45.0f && elevDeg <= 50.0f && std::fabs(azimDeg) <= 55.0f);
            }
        }

        if (aimValid && !systemGesture && (handInActiveZone || handPinchMode != HandPinchMode::None)) {
            rightAimPose = aimState.aimPose;
            hasRightAimPose = true;
        }

        const bool idxFlag = (aimState.status & XR_HAND_TRACKING_AIM_INDEX_PINCHING_BIT_FB) != 0;
        const bool midFlag = (aimState.status & XR_HAND_TRACKING_AIM_MIDDLE_PINCHING_BIT_FB) != 0;
        const bool rawIdx = handIndexRaw
            ? (idxFlag || aimState.pinchStrengthIndex >= 0.50f)
            : (idxFlag || aimState.pinchStrengthIndex >= 0.82f);
        const bool rawMid = handMiddleRaw
            ? (midFlag || aimState.pinchStrengthMiddle >= 0.50f)
            : (midFlag || aimState.pinchStrengthMiddle >= 0.82f);
        handIndexRaw = rawIdx;
        handMiddleRaw = rawMid;

        auto openOscFromHand = [&]() {
            snapOscAnchor();
            oscVisible.store(true);
            lastPtrHit = false;
            lastPtrU = -1.0f;
            lastPtrV = -1.0f;
            notifyAction(env, kActionOscOpened, 0.0f);
        };

        auto now = std::chrono::steady_clock::now();

        switch (handPinchMode) {
            case HandPinchMode::None: {
                if (!handInActiveZone || now < handCooldownUntil) break;
                if (rawMid && (!rawIdx || aimState.pinchStrengthMiddle >= aimState.pinchStrengthIndex)) {
                    handPinchMode = HandPinchMode::Middle;
                    handMiddleStartPos = handPos;
                    handMiddleDragActive = false;
                } else if (rawIdx) {
                    if (oscVisible.load()) {
                        if (aimState.pinchStrengthMiddle <= aimState.pinchStrengthIndex + 0.15f) {
                            handPinchMode = HandPinchMode::IndexOsc;
                        }
                    } else if (aimState.pinchStrengthMiddle > 0.35f) {
                        handPinchMode = HandPinchMode::IndexPending;
                        handPendingStartTime = now;
                        handIndexStartPos = handPos;
                        handIndexMaxDist = 0.0f;
                        handIndexFlickFired = false;
                    } else {
                        handPinchMode = HandPinchMode::IndexClosed;
                        handIndexStartPos = handPos;
                        handIndexMaxDist = 0.0f;
                        handIndexFlickFired = false;
                    }
                }
                break;
            }
            case HandPinchMode::IndexPending: {
                if (rawMid) {
                    handPinchMode = HandPinchMode::Middle;
                    handMiddleStartPos = handPos;
                    handMiddleDragActive = false;
                } else if (!rawIdx) {
                    openOscFromHand();
                    handPinchMode = HandPinchMode::None;
                    handCooldownUntil = now + std::chrono::milliseconds(150);
                } else if (std::chrono::duration_cast<std::chrono::milliseconds>(now - handPendingStartTime).count() >= 65) {
                    handPinchMode = HandPinchMode::IndexClosed;
                    handIndexFlickFired = false;
                    handIndexMaxDist = 0.0f;
                }
                break;
            }
            case HandPinchMode::IndexOsc: {
                if (!rawIdx) {
                    handPinchMode = HandPinchMode::None;
                    handCooldownUntil = now + std::chrono::milliseconds(100);
                }
                break;
            }
            case HandPinchMode::IndexClosed: {
                Vec3 delta = vecSub(handPos, handIndexStartPos);
                float dx = vecDot(delta, headRight);
                float dy = vecDot(delta, headUp);
                float dist3 = std::sqrt(vecDot(delta, delta));
                handIndexMaxDist = std::max(handIndexMaxDist, dist3);

                if (rawIdx) {
                    if (!handIndexFlickFired &&
                        std::fabs(dx) >= 0.09f &&
                        std::fabs(dx) > std::fabs(dy) * 1.45f) {
                        notifyAction(env, kActionSeek, dx > 0.0f ? 60.0f : -60.0f);
                        notifyAction(env, kActionHandHint, dx > 0.0f ? 1.0f : -1.0f);
                        handIndexFlickFired = true;
                    }
                } else {
                    if (!handIndexFlickFired) {
                        if (std::fabs(dx) >= 0.075f && std::fabs(dx) > std::fabs(dy) * 1.45f) {
                            notifyAction(env, kActionSeek, dx > 0.0f ? 60.0f : -60.0f);
                            notifyAction(env, kActionHandHint, dx > 0.0f ? 1.0f : -1.0f);
                        } else if (handIndexMaxDist < 0.06f) {
                            openOscFromHand();
                        }
                    }
                    handPinchMode = HandPinchMode::None;
                    handCooldownUntil = now + std::chrono::milliseconds(150);
                }
                break;
            }
            case HandPinchMode::Middle: {
                Vec3 delta = vecSub(handPos, handMiddleStartPos);
                float dist3 = std::sqrt(vecDot(delta, delta));
                Vec3 rel = vecSub(handPos, headPos);
                float relLen = std::sqrt(vecDot(rel, rel));
                float handYaw = 0.0f, handPitch = 0.0f;
                if (relLen > 1e-4f) {
                    extractYawPitchFromDir(vecScale(rel, 1.0f / relLen), handYaw, handPitch);
                }

                if (rawMid) {
                    if (!handMiddleDragActive && dist3 >= 0.04f && relLen > 1e-4f) {
                        handMiddleDragActive = true;
                        isDraggingScreen = true;
                        dragStartHandYaw = handYaw;
                        dragStartHandPitch = handPitch;
                        dragStartYawOffset = yawOffset;
                        dragStartPitchOffset = pitchOffset;
                        notifyAction(env, kActionHandHint, 3.0f);
                    } else if (handMiddleDragActive && relLen > 1e-4f) {
                        isDraggingScreen = true;
                        float dYaw = wrapAngleRad(handYaw - dragStartHandYaw) * 1.15f;
                        float dPitch = (handPitch - dragStartHandPitch) * 1.15f;
                        yawOffset = wrapAngleRad(dragStartYawOffset + dYaw);
                        pitchOffset = std::clamp(dragStartPitchOffset + dPitch, -80.0f * kDegToRad, 80.0f * kDegToRad);
                    }
                } else {
                    if (!handMiddleDragActive) {
                        notifyAction(env, kActionPlayPause, 0.0f);
                        notifyAction(env, kActionHandHint, 2.0f);
                    } else {
                        notifyAction(env, kActionHandHint, 4.0f);
                    }
                    handMiddleDragActive = false;
                    isDraggingScreen = false;
                    handPinchMode = HandPinchMode::None;
                    handCooldownUntil = now + std::chrono::milliseconds(150);
                }
                break;
            }
        }
    }

    void pollActions(JNIEnv* env, float dt, XrTime displayTime) {
        if (sessionState != XR_SESSION_STATE_FOCUSED) return;

        XrActiveActionSet active{actionSet, XR_NULL_PATH};
        XrActionsSyncInfo sync{XR_TYPE_ACTIONS_SYNC_INFO};
        sync.countActiveActionSets = 1;
        sync.activeActionSets = &active;
        if (XR_FAILED(xrSyncActions(session, &sync))) return;

        updateRightAimPose(displayTime);

        if (boolPressed(actPlayPause)) notifyAction(env, kActionPlayPause, 0.0f);
        if (boolPressed(actExit)) notifyAction(env, kActionExit, 0.0f);
        if (boolPressed(actCycleMode)) notifyAction(env, kActionCycleMode, 0.0f);
        if (boolPressed(actLeftStickClick)) notifyAction(env, kActionCycleStereo, 0.0f);
        if (boolPressed(actRecenter) || boolPressed(actRightStickClick)) {
            recenterToLastPose();
            notifyAction(env, kActionRecenter, 0.0f);
        }

        if (hasControllerAimPose) {
            usingHandInput = false;
            resetHandPinchState();

            // Hold Right Grip to grab & drag the VR screen smoothly
            bool rGrip = floatState(actRightGrip) > 0.6f;
            if (rGrip) {
                Quat handQ{rightAimPose.orientation.x, rightAimPose.orientation.y, rightAimPose.orientation.z, rightAimPose.orientation.w};
                float handYaw = 0.0f, handPitch = 0.0f;
                extractYawPitch(handQ, handYaw, handPitch);
                if (!isDraggingScreen) {
                    isDraggingScreen = true;
                    dragStartHandYaw = handYaw;
                    dragStartHandPitch = handPitch;
                    dragStartYawOffset = yawOffset;
                    dragStartPitchOffset = pitchOffset;
                } else {
                    float dYaw = wrapAngleRad(handYaw - dragStartHandYaw);
                    float dPitch = handPitch - dragStartHandPitch;
                    yawOffset = wrapAngleRad(dragStartYawOffset + dYaw);
                    pitchOffset = std::clamp(dragStartPitchOffset + dPitch, -80.0f * kDegToRad, 80.0f * kDegToRad);
                }
            } else {
                isDraggingScreen = false;
            }
        } else {
            if (!handMiddleDragActive) {
                isDraggingScreen = false;
            }
            pollRightHand(env, displayTime);
        }

        auto now = std::chrono::steady_clock::now();
        XrVector2f rStick = vec2State(actRightStick);
        if (std::fabs(rStick.x) > 0.65f) {
            if (std::chrono::duration_cast<std::chrono::milliseconds>(now - lastRightSeek).count() >= 350) {
                lastRightSeek = now;
                notifyAction(env, kActionSeek, rStick.x > 0.0f ? 10.0f : -10.0f);
            }
        } else {
            lastRightSeek = {};
        }

        XrVector2f lStick = vec2State(actLeftStick);
        if (std::fabs(lStick.x) > 0.65f) {
            if (std::chrono::duration_cast<std::chrono::milliseconds>(now - lastLeftSeek).count() >= 450) {
                lastLeftSeek = now;
                notifyAction(env, kActionSeek, lStick.x > 0.0f ? 60.0f : -60.0f);
            }
        } else {
            lastLeftSeek = {};
        }

        if (std::fabs(rStick.y) > 0.25f) {
            float cur = subPitchDeg.load();
            float next = std::clamp(cur + rStick.y * 28.0f * dt, -35.0f, 10.0f);
            if (std::fabs(next - cur) > 0.05f) {
                subPitchDeg.store(next);
                notifyAction(env, kActionSubAngle, next);
            }
        }

        if (std::fabs(lStick.y) > 0.25f) {
            float cur = subDistanceM.load();
            float next = std::clamp(cur + lStick.y * 1.8f * dt, kMinSubDistM, kMaxSubDistM);
            if (std::fabs(next - cur) > 0.01f) {
                subDistanceM.store(next);
                notifyAction(env, kActionSubDepth, next);
            }
        }

        bool lGrip = floatState(actLeftGrip) > 0.75f;
        if (lGrip && !prevLeftGrip) notifyAction(env, kActionToggleBilingual, 0.0f);
        prevLeftGrip = lGrip;
    }

    void uploadSubQuadIfDirty() {
        std::vector<uint8_t> localCopy;
        int32_t w = 0, h = 0;
        {
            std::lock_guard<std::mutex> lock(subMutex);
            if (!subDirty || subPixels.empty() || subW <= 0 || subH <= 0) return;
            localCopy.swap(subPixels);
            w = subW;
            h = subH;
            subDirty = false;
        }
        uint32_t imgIdx = 0;
        XrSwapchainImageAcquireInfo acq{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
        if (XR_FAILED(xrAcquireSwapchainImage(subSwapchain.handle, &acq, &imgIdx))) return;
        XrSwapchainImageWaitInfo waitInfo{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO};
        waitInfo.timeout = XR_INFINITE_DURATION;
        if (XR_SUCCEEDED(xrWaitSwapchainImage(subSwapchain.handle, &waitInfo))) {
            uploadFlippedRgba(subSwapchain.images[imgIdx].image, localCopy, w, h, subSwapchain.width, subSwapchain.height);
            subHasContent = true;
        }
        XrSwapchainImageReleaseInfo rel{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
        xrReleaseSwapchainImage(subSwapchain.handle, &rel);
    }

    void uploadOscQuadIfDirty() {
        std::vector<uint8_t> localCopy;
        int32_t w = 0, h = 0;
        {
            std::lock_guard<std::mutex> lock(oscMutex);
            if (!oscDirty || oscPixels.empty() || oscW <= 0 || oscH <= 0) return;
            localCopy.swap(oscPixels);
            w = oscW;
            h = oscH;
            oscDirty = false;
        }
        uint32_t imgIdx = 0;
        XrSwapchainImageAcquireInfo acq{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
        if (XR_FAILED(xrAcquireSwapchainImage(oscSwapchain.handle, &acq, &imgIdx))) return;
        XrSwapchainImageWaitInfo waitInfo{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO};
        waitInfo.timeout = XR_INFINITE_DURATION;
        if (XR_SUCCEEDED(xrWaitSwapchainImage(oscSwapchain.handle, &waitInfo))) {
            uploadFlippedRgba(oscSwapchain.images[imgIdx].image, localCopy, w, h, oscSwapchain.width, oscSwapchain.height);
            oscHasContent = true;
        }
        XrSwapchainImageReleaseInfo rel{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
        xrReleaseSwapchainImage(oscSwapchain.handle, &rel);
    }

    void uploadToastQuadIfDirty() {
        std::vector<uint8_t> localCopy;
        int32_t w = 0, h = 0;
        {
            std::lock_guard<std::mutex> lock(toastMutex);
            if (!toastDirty || toastPixels.empty() || toastW <= 0 || toastH <= 0) return;
            localCopy.swap(toastPixels);
            w = toastW;
            h = toastH;
            toastDirty = false;
        }
        uint32_t imgIdx = 0;
        XrSwapchainImageAcquireInfo acq{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
        if (XR_FAILED(xrAcquireSwapchainImage(toastSwapchain.handle, &acq, &imgIdx))) return;
        XrSwapchainImageWaitInfo waitInfo{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO};
        waitInfo.timeout = XR_INFINITE_DURATION;
        if (XR_SUCCEEDED(xrWaitSwapchainImage(toastSwapchain.handle, &waitInfo))) {
            uploadFlippedRgba(toastSwapchain.images[imgIdx].image, localCopy, w, h, toastSwapchain.width, toastSwapchain.height);
            toastHasContent = true;
        }
        XrSwapchainImageReleaseInfo rel{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
        xrReleaseSwapchainImage(toastSwapchain.handle, &rel);
    }

    void updateLaserGeometry(const Vec3& origin, const Vec3& dir, float length) {
        Vec3 ref = (std::fabs(dir.y) < 0.9f) ? Vec3{0.0f, 1.0f, 0.0f} : Vec3{1.0f, 0.0f, 0.0f};
        Vec3 side = vecNormalize(vecCross(dir, ref));
        Vec3 upR = vecNormalize(vecCross(side, dir));
        constexpr float hw = 0.0035f;
        Vec3 end = vecAdd(origin, vecScale(dir, length));

        Vec3 v[8] = {
            vecSub(origin, vecScale(side, hw)),
            vecAdd(origin, vecScale(side, hw)),
            vecAdd(end, vecScale(side, hw)),
            vecSub(end, vecScale(side, hw)),
            vecSub(origin, vecScale(upR, hw)),
            vecAdd(origin, vecScale(upR, hw)),
            vecAdd(end, vecScale(upR, hw)),
            vecSub(end, vecScale(upR, hw)),
        };
        float data[24];
        for (int i = 0; i < 8; ++i) {
            data[i * 3 + 0] = v[i].x;
            data[i * 3 + 1] = v[i].y;
            data[i * 3 + 2] = v[i].z;
        }
        glBindBuffer(GL_ARRAY_BUFFER, laserVbo);
        glBufferSubData(GL_ARRAY_BUFFER, 0, sizeof(data), data);
        glBindBuffer(GL_ARRAY_BUFFER, 0);
    }

    void renderFrame(JNIEnv* env, jfloatArray texMatrixArr, float texMatrix[16]) {
        XrFrameWaitInfo waitInfo{XR_TYPE_FRAME_WAIT_INFO};
        XrFrameState frameState{XR_TYPE_FRAME_STATE};
        if (XR_FAILED(xrWaitFrame(session, &waitInfo, &frameState))) return;

        XrFrameBeginInfo beginInfo{XR_TYPE_FRAME_BEGIN_INFO};
        if (XR_FAILED(xrBeginFrame(session, &beginInfo))) return;

        pollActions(env, std::clamp(
            std::chrono::duration<float>(std::chrono::steady_clock::now() - lastFrameTime).count(),
            0.001f,
            0.1f), frameState.predictedDisplayTime);
        lastFrameTime = std::chrono::steady_clock::now();

        std::vector<XrCompositionLayerBaseHeader*> layers;
        XrCompositionLayerProjection projLayer{XR_TYPE_COMPOSITION_LAYER_PROJECTION};
        std::vector<XrCompositionLayerProjectionView> projViews;
        XrCompositionLayerEquirect2KHR eqLayerL{XR_TYPE_COMPOSITION_LAYER_EQUIRECT2_KHR};
        XrCompositionLayerEquirect2KHR eqLayerR{XR_TYPE_COMPOSITION_LAYER_EQUIRECT2_KHR};
        XrCompositionLayerQuad flatLayerL{XR_TYPE_COMPOSITION_LAYER_QUAD};
        XrCompositionLayerQuad flatLayerR{XR_TYPE_COMPOSITION_LAYER_QUAD};
        XrCompositionLayerQuad subLayer{XR_TYPE_COMPOSITION_LAYER_QUAD};
        XrCompositionLayerQuad oscLayer{XR_TYPE_COMPOSITION_LAYER_QUAD};
        XrCompositionLayerQuad toastLayer{XR_TYPE_COMPOSITION_LAYER_QUAD};

        XrCompositionLayerSettingsFB videoLayerSettings{XR_TYPE_COMPOSITION_LAYER_SETTINGS_FB};
        XrCompositionLayerImageLayoutFB videoImageLayout{XR_TYPE_COMPOSITION_LAYER_IMAGE_LAYOUT_FB};
        videoImageLayout.flags = XR_COMPOSITION_LAYER_IMAGE_LAYOUT_VERTICAL_FLIP_BIT_FB;
        int qFilter = qualityFilter.load();
        if (qFilter == 3) {
            videoLayerSettings.layerFlags = extAutoLayerFilter
                ? (XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SUPER_SAMPLING_BIT_FB |
                   XR_COMPOSITION_LAYER_SETTINGS_AUTO_LAYER_FILTER_BIT_META)
                : XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SUPER_SAMPLING_BIT_FB;
        } else if (qFilter == 1) {
            videoLayerSettings.layerFlags =
                XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SUPER_SAMPLING_BIT_FB |
                XR_COMPOSITION_LAYER_SETTINGS_NORMAL_SHARPENING_BIT_FB;
        } else if (qFilter == 2) {
            videoLayerSettings.layerFlags =
                XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SUPER_SAMPLING_BIT_FB |
                XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SHARPENING_BIT_FB;
        } else {
            videoLayerSettings.layerFlags =
                XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SUPER_SAMPLING_BIT_FB;
        }
        XrCompositionLayerSettingsFB uiLayerSettings{XR_TYPE_COMPOSITION_LAYER_SETTINGS_FB};
        uiLayerSettings.layerFlags =
            XR_COMPOSITION_LAYER_SETTINGS_QUALITY_SUPER_SAMPLING_BIT_FB |
            XR_COMPOSITION_LAYER_SETTINGS_NORMAL_SHARPENING_BIT_FB;

        if (frameState.shouldRender) {
            XrViewLocateInfo locInfo{XR_TYPE_VIEW_LOCATE_INFO};
            locInfo.viewConfigurationType = XR_VIEW_CONFIGURATION_TYPE_PRIMARY_STEREO;
            locInfo.displayTime = frameState.predictedDisplayTime;
            locInfo.space = localSpace;

            XrViewState viewState{XR_TYPE_VIEW_STATE};
            uint32_t viewCount = static_cast<uint32_t>(eyeSwapchains.size());
            std::vector<XrView> views(viewCount, {XR_TYPE_VIEW});
            if (XR_SUCCEEDED(xrLocateViews(session, &locInfo, &viewState, viewCount, &viewCount, views.data())) &&
                (viewState.viewStateFlags & XR_VIEW_STATE_ORIENTATION_VALID_BIT) != 0) {

                Vec3 midPos{
                    (views[0].pose.position.x + views[1].pose.position.x) * 0.5f,
                    (views[0].pose.position.y + views[1].pose.position.y) * 0.5f,
                    (views[0].pose.position.z + views[1].pose.position.z) * 0.5f,
                };
                lastMidPose.position = {midPos.x, midPos.y, midPos.z};
                lastMidPose.orientation = views[0].pose.orientation;
                hasValidPose = true;

                if (recenterRequested.exchange(false)) recenterToLastPose();
                if (oscAnchorRequested.exchange(false)) snapOscAnchor();

                Quat oscAnchorQ = quatNormalize(quatMul(
                    quatFromAxisAngle(0.0f, 1.0f, 0.0f, oscYaw),
                    quatFromAxisAngle(1.0f, 0.0f, 0.0f, oscPitch)));
                Quat qOscPitch = quatFromAxisAngle(1.0f, 0.0f, 0.0f, kOscPitchDeg * kDegToRad);
                Quat qOsc = quatNormalize(quatMul(oscAnchorQ, qOscPitch));
                Vec3 oscOffset = quatRotate(qOsc, {0.0f, 0.0f, -kOscDistanceM});
                Vec3 oscCenter = vecAdd(midPos, oscOffset);

                bool showOscNow = oscVisible.load();
                bool trigDown = (sessionState == XR_SESSION_STATE_FOCUSED) && (
                    usingHandInput
                        ? (handPinchMode == HandPinchMode::IndexOsc && handIndexRaw)
                        : (floatState(actRightTrigger) > 0.72f)
                );
                bool trigPressed = trigDown && !prevTriggerDown;
                bool trigReleased = !trigDown && prevTriggerDown;
                prevTriggerDown = trigDown;

                bool ptrHit = false;
                float ptrU = -1.0f;
                float ptrV = -1.0f;
                Vec3 rayOrigin{0.0f, 0.0f, 0.0f};
                Vec3 rayDir{0.0f, 0.0f, -1.0f};
                float rayLen = 2.5f;

                if (!isDraggingScreen && showOscNow && hasRightAimPose) {
                    Quat aimQ{
                        rightAimPose.orientation.x,
                        rightAimPose.orientation.y,
                        rightAimPose.orientation.z,
                        rightAimPose.orientation.w,
                    };
                    rayOrigin = {rightAimPose.position.x, rightAimPose.position.y, rightAimPose.position.z};
                    rayDir = vecNormalize(quatRotate(aimQ, {0.0f, 0.0f, -1.0f}));

                    Vec3 qRight = quatRotate(qOsc, {1.0f, 0.0f, 0.0f});
                    Vec3 qUp = quatRotate(qOsc, {0.0f, 1.0f, 0.0f});
                    Vec3 qNormal = quatRotate(qOsc, {0.0f, 0.0f, 1.0f});
                    float denom = vecDot(rayDir, qNormal);
                    if (std::fabs(denom) > 1e-4f) {
                        float t = vecDot(vecSub(oscCenter, rayOrigin), qNormal) / denom;
                        if (t > 0.05f && t < 10.0f) {
                            Vec3 p = vecAdd(rayOrigin, vecScale(rayDir, t));
                            Vec3 rel = vecSub(p, oscCenter);
                            float u = vecDot(rel, qRight) / kOscWidthM + 0.5f;
                            float v = 0.5f - vecDot(rel, qUp) / kOscHeightM;
                            if (u >= 0.0f && u <= 1.0f && v >= 0.0f && v <= 1.0f) {
                                ptrHit = true;
                                ptrU = u;
                                ptrV = v;
                                rayLen = t;
                            }
                        }
                    }
                    updateLaserGeometry(rayOrigin, rayDir, rayLen);
                }

                if (!isDraggingScreen && sessionState == XR_SESSION_STATE_FOCUSED) {
                    if (!showOscNow) {
                        if (!usingHandInput && trigPressed) {
                            snapOscAnchor();
                            oscVisible.store(true);
                            showOscNow = true;
                            lastPtrHit = false;
                            lastPtrU = -1.0f;
                            lastPtrV = -1.0f;
                            notifyAction(env, kActionOscOpened, 0.0f);
                        }
                    } else {
                        bool moved = (ptrHit != lastPtrHit) ||
                            (ptrHit && (std::fabs(ptrU - lastPtrU) > 0.004f || std::fabs(ptrV - lastPtrV) > 0.004f));
                        if (moved || trigPressed || trigReleased) {
                            lastPtrHit = ptrHit;
                            lastPtrU = ptrU;
                            lastPtrV = ptrV;
                            notifyPointer(env, ptrHit, ptrU, ptrV, trigDown, trigPressed, trigReleased);
                        }
                    }
                }

                int projType = projectionType.load();
                int stMode = stereoMode.load();
                bool supportsDirect = (directVideoSwapchain != XR_NULL_HANDLE) &&
                    (projType == 0 || projType == 1 || projType == 5);
                bool useDirectNow = supportsDirect && directVideoReady.load();

                if (directVideoSwapchain != XR_NULL_HANDLE) {
                    int32_t wantW = pendingDirectW.load();
                    int32_t wantH = pendingDirectH.load();
                    if (wantW > 0 && wantH > 0 &&
                        (wantW != lastAttemptedDirectW || wantH != lastAttemptedDirectH)) {
                        lastAttemptedDirectW = wantW;
                        lastAttemptedDirectH = wantH;
                        XrSwapchainStateAndroidSurfaceDimensionsFB beforeDims{XR_TYPE_SWAPCHAIN_STATE_ANDROID_SURFACE_DIMENSIONS_FB};
                        XrResult beforeRes = XR_ERROR_FUNCTION_UNSUPPORTED;
                        if (pfnGetSwapchainState) {
                            beforeRes = pfnGetSwapchainState(
                                directVideoSwapchain,
                                reinterpret_cast<XrSwapchainStateBaseHeaderFB*>(&beforeDims));
                        }
                        if (extAndroidSurfaceDims && pfnUpdateSwapchain) {
                            XrSwapchainStateAndroidSurfaceDimensionsFB nextDims{XR_TYPE_SWAPCHAIN_STATE_ANDROID_SURFACE_DIMENSIONS_FB};
                            nextDims.width = static_cast<uint32_t>(wantW);
                            nextDims.height = static_cast<uint32_t>(wantH);
                            XrResult updRes = pfnUpdateSwapchain(
                                directVideoSwapchain,
                                reinterpret_cast<const XrSwapchainStateBaseHeaderFB*>(&nextDims));
                            XrSwapchainStateAndroidSurfaceDimensionsFB afterDims{XR_TYPE_SWAPCHAIN_STATE_ANDROID_SURFACE_DIMENSIONS_FB};
                            XrResult afterRes = XR_ERROR_FUNCTION_UNSUPPORTED;
                            if (pfnGetSwapchainState) {
                                afterRes = pfnGetSwapchainState(
                                    directVideoSwapchain,
                                    reinterpret_cast<XrSwapchainStateBaseHeaderFB*>(&afterDims));
                            }
                            if (XR_SUCCEEDED(updRes)) {
                                if (XR_SUCCEEDED(afterRes) && afterDims.width > 0 && afterDims.height > 0) {
                                    directSurfW = static_cast<int32_t>(afterDims.width);
                                    directSurfH = static_cast<int32_t>(afterDims.height);
                                } else {
                                    directSurfW = wantW;
                                    directSurfH = wantH;
                                }
                            }
                            LOGI("Direct Surface resize req=%dx%d before=%ux%u(r=%d) upd=%d after=%ux%u(r=%d) active=%dx%d",
                                 wantW, wantH,
                                 beforeDims.width, beforeDims.height, beforeRes,
                                 updRes,
                                 afterDims.width, afterDims.height, afterRes,
                                 directSurfW, directSurfH);
                        } else {
                            LOGI("Direct Surface resize unavailable (want=%dx%d, before=%ux%u r=%d, active=%dx%d)",
                                 wantW, wantH,
                                 beforeDims.width, beforeDims.height, beforeRes,
                                 directSurfW, directSurfH);
                        }
                    }
                }

                uint64_t activeFlags = static_cast<uint64_t>(videoLayerSettings.layerFlags);
                int directFlag = useDirectNow ? 1 : 0;
                if (projType != lastLoggedProj || stMode != lastLoggedStereo ||
                    directFlag != lastLoggedDirect || qFilter != lastLoggedFilter ||
                    activeFlags != lastLoggedLayerFlags ||
                    directSurfW != lastLoggedSurfW || directSurfH != lastLoggedSurfH) {
                    lastLoggedProj = projType;
                    lastLoggedStereo = stMode;
                    lastLoggedDirect = directFlag;
                    lastLoggedFilter = qFilter;
                    lastLoggedLayerFlags = activeFlags;
                    lastLoggedSurfW = directSurfW;
                    lastLoggedSurfH = directSurfH;
                    LOGI("Render state: proj=%d stereo=%d directHQ=%d surf=%dx%d filter=%d layerFlags=0x%llx",
                         projType, stMode, directFlag,
                         directSurfW, directSurfH,
                         qFilter, static_cast<unsigned long long>(activeFlags));
                }

                if (!supportsDirect) {
                    jboolean updated = env->CallBooleanMethod(activityRef, midUpdateVideoFrame, texMatrixArr);
                    checkAndClearJniException(env, "updateVideoFrame");
                    if (updated) {
                        env->GetFloatArrayRegion(texMatrixArr, 0, 16, texMatrix);
                        hasVideoFrame = true;
                    }
                }

                uploadSubQuadIfDirty();
                uploadOscQuadIfDirty();
                uploadToastQuadIfDirty();

                Quat anchorQ = quatNormalize(quatMul(
                    quatFromAxisAngle(0.0f, 1.0f, 0.0f, yawOffset),
                    quatFromAxisAngle(1.0f, 0.0f, 0.0f, pitchOffset)));
                bool drawLaser = showOscNow && hasRightAimPose && !isDraggingScreen;

                if (useDirectNow) {
                    XrRect2Di leftRect, rightRect;
                    if (stMode == 0) {
                        leftRect = {{0, 0}, {directSurfW / 2, directSurfH}};
                        rightRect = {{directSurfW / 2, 0}, {directSurfW / 2, directSurfH}};
                    } else if (stMode == 1) {
                        leftRect = {{directSurfW / 2, 0}, {directSurfW / 2, directSurfH}};
                        rightRect = {{0, 0}, {directSurfW / 2, directSurfH}};
                    } else if (stMode == 2) {
                        if (extImageLayout) {
                            leftRect = {{0, 0}, {directSurfW, directSurfH / 2}};
                            rightRect = {{0, directSurfH / 2}, {directSurfW, directSurfH / 2}};
                        } else {
                            leftRect = {{0, directSurfH / 2}, {directSurfW, directSurfH / 2}};
                            rightRect = {{0, 0}, {directSurfW, directSurfH / 2}};
                        }
                    } else {
                        leftRect = {{0, 0}, {directSurfW, directSurfH}};
                        rightRect = leftRect;
                    }

                    const void* videoNext = nullptr;
                    if (extLayerSettings) {
                        videoLayerSettings.next = nullptr;
                        videoNext = &videoLayerSettings;
                    }
                    if (extImageLayout) {
                        videoImageLayout.next = const_cast<void*>(videoNext);
                        videoNext = &videoImageLayout;
                    }
                    if (projType == 0 || projType == 1) {
                        float horiz = (projType == 1) ? (2.0f * kPi) : kPi;
                        auto fillEq = [&](XrCompositionLayerEquirect2KHR& layer, XrEyeVisibility vis, const XrRect2Di& rect) {
                            layer.next = videoNext;
                            layer.layerFlags = 0;
                            layer.space = localSpace;
                            layer.eyeVisibility = vis;
                            layer.subImage.swapchain = directVideoSwapchain;
                            layer.subImage.imageRect = rect;
                            layer.subImage.imageArrayIndex = 0;
                            layer.pose.orientation = {anchorQ.x, anchorQ.y, anchorQ.z, anchorQ.w};
                            layer.pose.position = {0.0f, 0.0f, 0.0f};
                            layer.radius = 0.0f;
                            layer.centralHorizontalAngle = horiz;
                            layer.upperVerticalAngle = kPi * 0.5f;
                            layer.lowerVerticalAngle = -kPi * 0.5f;
                        };
                        if (stMode == 3) {
                            fillEq(eqLayerL, XR_EYE_VISIBILITY_BOTH, leftRect);
                            layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&eqLayerL));
                        } else {
                            fillEq(eqLayerL, XR_EYE_VISIBILITY_LEFT, leftRect);
                            fillEq(eqLayerR, XR_EYE_VISIBILITY_RIGHT, rightRect);
                            layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&eqLayerL));
                            layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&eqLayerR));
                        }
                    } else {
                        float aspect = std::clamp(videoAspect.load(), 0.5f, 4.0f);
                        float w = 3.6f;
                        float h = w / aspect;
                        Vec3 screenPos = vecAdd(midPos, quatRotate(anchorQ, {0.0f, 0.0f, -3.0f}));
                        auto fillFlat = [&](XrCompositionLayerQuad& layer, XrEyeVisibility vis, const XrRect2Di& rect) {
                            layer.next = videoNext;
                            layer.layerFlags = 0;
                            layer.space = localSpace;
                            layer.eyeVisibility = vis;
                            layer.subImage.swapchain = directVideoSwapchain;
                            layer.subImage.imageRect = rect;
                            layer.subImage.imageArrayIndex = 0;
                            layer.pose.orientation = {anchorQ.x, anchorQ.y, anchorQ.z, anchorQ.w};
                            layer.pose.position = {screenPos.x, screenPos.y, screenPos.z};
                            layer.size = {w, h};
                        };
                        if (stMode == 3) {
                            fillFlat(flatLayerL, XR_EYE_VISIBILITY_BOTH, leftRect);
                            layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&flatLayerL));
                        } else {
                            fillFlat(flatLayerL, XR_EYE_VISIBILITY_LEFT, leftRect);
                            fillFlat(flatLayerR, XR_EYE_VISIBILITY_RIGHT, rightRect);
                            layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&flatLayerL));
                            layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&flatLayerR));
                        }
                    }
                }

                // Run GLES eye pass when needed (either fallback/Fisheye video OR transparent laser overlay).
                bool needGlesEyes = !useDirectNow || drawLaser;
                if (needGlesEyes) {
                    float modelMat[16];
                    mat4FromPose(modelMat, {midPos.x, midPos.y, midPos.z}, anchorQ);
                    const GlMesh& mesh = (projType == 0) ? hemiMesh : (projType == 5) ? flatMesh : sphereMesh;
                    float fisheyeFov = (projType == 2) ? 180.0f : (projType == 3) ? 190.0f : 200.0f;

                    projViews.resize(viewCount, {XR_TYPE_COMPOSITION_LAYER_PROJECTION_VIEW});
                    glBindFramebuffer(GL_FRAMEBUFFER, eyeFbo);
                    glDisable(GL_DEPTH_TEST);
                    glDisable(GL_CULL_FACE);

                    for (uint32_t i = 0; i < viewCount; ++i) {
                        SwapchainState& sc = eyeSwapchains[i];
                        uint32_t imgIdx = 0;
                        XrSwapchainImageAcquireInfo acq{XR_TYPE_SWAPCHAIN_IMAGE_ACQUIRE_INFO};
                        if (XR_FAILED(xrAcquireSwapchainImage(sc.handle, &acq, &imgIdx))) continue;
                        XrSwapchainImageWaitInfo swWait{XR_TYPE_SWAPCHAIN_IMAGE_WAIT_INFO};
                        swWait.timeout = XR_INFINITE_DURATION;
                        xrWaitSwapchainImage(sc.handle, &swWait);

                        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, sc.images[imgIdx].image, 0);
                        glViewport(0, 0, sc.width, sc.height);
                        if (useDirectNow) {
                            glClearColor(0.0f, 0.0f, 0.0f, 0.0f);
                        } else {
                            glClearColor(0.043f, 0.055f, 0.078f, 1.0f);
                        }
                        glClear(GL_COLOR_BUFFER_BIT);

                        float projMat[16], camMat[16], viewMat[16], vpMat[16];
                        mat4CreateProjectionFov(projMat, views[i].fov, 0.1f, 50.0f);
                        Quat eyeQ{
                            views[i].pose.orientation.x,
                            views[i].pose.orientation.y,
                            views[i].pose.orientation.z,
                            views[i].pose.orientation.w,
                        };
                        mat4FromPose(camMat, views[i].pose.position, eyeQ);
                        mat4InvertRigid(viewMat, camMat);
                        mat4Mul(vpMat, projMat, viewMat);

                        if (!useDirectNow && !supportsDirect && hasVideoFrame) {
                            float mvpMat[16];
                            mat4Mul(mvpMat, vpMat, modelMat);
                            glUseProgram(program);
                            glUniformMatrix4fv(locMvp, 1, GL_FALSE, mvpMat);
                            glUniformMatrix4fv(locTexMatrix, 1, GL_FALSE, texMatrix);
                            glUniform1i(locEye, static_cast<GLint>(i));
                            glUniform1i(locProjectionType, static_cast<GLint>(projType));
                            glUniform1i(locStereoMode, static_cast<GLint>(stMode));
                            glUniform1f(locFisheyeFovDeg, fisheyeFov);
                            glUniform1i(locLinearizeSrgb, eyeSwapchainIsSrgb ? 1 : 0);

                            glActiveTexture(GL_TEXTURE0);
                            glBindTexture(GL_TEXTURE_EXTERNAL_OES, videoTexId);
                            glUniform1i(locVideoTex, 0);

                            glBindVertexArray(mesh.vao);
                            glDrawElements(GL_TRIANGLES, mesh.indexCount, GL_UNSIGNED_INT, nullptr);
                            glBindVertexArray(0);
                            glBindTexture(GL_TEXTURE_EXTERNAL_OES, 0);
                        }

                        if (drawLaser) {
                            glEnable(GL_BLEND);
                            glBlendFunc(GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA);
                            glUseProgram(laserProgram);
                            glUniformMatrix4fv(locLaserVp, 1, GL_FALSE, vpMat);
                            if (ptrHit) {
                                glUniform4f(locLaserColor, 0.25f, 0.85f, 1.0f, 0.92f);
                            } else {
                                glUniform4f(locLaserColor, 0.90f, 0.95f, 1.0f, 0.55f);
                            }
                            glBindVertexArray(laserVao);
                            glDrawElements(GL_TRIANGLES, 12, GL_UNSIGNED_SHORT, nullptr);
                            glBindVertexArray(0);
                            glDisable(GL_BLEND);
                        }

                        glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0, GL_TEXTURE_2D, 0, 0);
                        XrSwapchainImageReleaseInfo rel{XR_TYPE_SWAPCHAIN_IMAGE_RELEASE_INFO};
                        xrReleaseSwapchainImage(sc.handle, &rel);

                        projViews[i].pose = views[i].pose;
                        projViews[i].fov = views[i].fov;
                        projViews[i].subImage.swapchain = sc.handle;
                        projViews[i].subImage.imageRect.offset = {0, 0};
                        projViews[i].subImage.imageRect.extent = {sc.width, sc.height};
                        projViews[i].subImage.imageArrayIndex = 0;
                    }
                    glBindFramebuffer(GL_FRAMEBUFFER, 0);

                    projLayer.next = (!useDirectNow && extLayerSettings) ? &videoLayerSettings : nullptr;
                    projLayer.layerFlags = useDirectNow ? XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT : 0;
                    projLayer.space = localSpace;
                    projLayer.viewCount = viewCount;
                    projLayer.views = projViews.data();
                    layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&projLayer));
                }

                if (subVisible.load() && subHasContent) {
                    float dist = subDistanceM.load();
                    float pitchRad = subPitchDeg.load() * kDegToRad;
                    bool follow = headFollow.load();

                    float qw = dist * 0.88f;
                    float qh = qw * (static_cast<float>(kSubQuadHeight) / static_cast<float>(kSubQuadWidth));
                    Quat qSubPitch = quatFromAxisAngle(1.0f, 0.0f, 0.0f, pitchRad);

                    subLayer.next = extLayerSettings ? &uiLayerSettings : nullptr;
                    subLayer.layerFlags = XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
                    int eyeMode = subEyeMode.load();
                    subLayer.eyeVisibility = (eyeMode == 1)
                        ? XR_EYE_VISIBILITY_RIGHT
                        : (eyeMode == 2)
                            ? XR_EYE_VISIBILITY_LEFT
                            : XR_EYE_VISIBILITY_BOTH;
                    subLayer.subImage.swapchain = subSwapchain.handle;
                    subLayer.subImage.imageRect.offset = {0, 0};
                    subLayer.subImage.imageRect.extent = {subSwapchain.width, subSwapchain.height};
                    subLayer.subImage.imageArrayIndex = 0;
                    subLayer.size = {qw, qh};

                    if (follow) {
                        Vec3 localOff = quatRotate(qSubPitch, {0.0f, 0.0f, -dist});
                        subLayer.space = viewSpace;
                        subLayer.pose.orientation = {qSubPitch.x, qSubPitch.y, qSubPitch.z, qSubPitch.w};
                        subLayer.pose.position = {localOff.x, localOff.y, localOff.z};
                    } else {
                        Quat qLocal = quatNormalize(quatMul(anchorQ, qSubPitch));
                        Vec3 localOff = quatRotate(qLocal, {0.0f, 0.0f, -dist});
                        subLayer.space = localSpace;
                        subLayer.pose.orientation = {qLocal.x, qLocal.y, qLocal.z, qLocal.w};
                        subLayer.pose.position = {
                            midPos.x + localOff.x,
                            midPos.y + localOff.y,
                            midPos.z + localOff.z,
                        };
                    }
                    layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&subLayer));
                }

                if (showOscNow && oscHasContent) {
                    oscLayer.next = extLayerSettings ? &uiLayerSettings : nullptr;
                    oscLayer.layerFlags = XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
                    oscLayer.eyeVisibility = XR_EYE_VISIBILITY_BOTH;
                    oscLayer.space = localSpace;
                    oscLayer.subImage.swapchain = oscSwapchain.handle;
                    oscLayer.subImage.imageRect.offset = {0, 0};
                    oscLayer.subImage.imageRect.extent = {oscSwapchain.width, oscSwapchain.height};
                    oscLayer.subImage.imageArrayIndex = 0;
                    oscLayer.size = {kOscWidthM, kOscHeightM};
                    oscLayer.pose.orientation = {qOsc.x, qOsc.y, qOsc.z, qOsc.w};
                    oscLayer.pose.position = {oscCenter.x, oscCenter.y, oscCenter.z};
                    layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&oscLayer));
                }

                if (toastVisible.load() && toastHasContent) {
                    Quat qToast = quatFromAxisAngle(1.0f, 0.0f, 0.0f, kToastPitchDeg * kDegToRad);
                    Vec3 toastOff = quatRotate(qToast, {0.0f, 0.0f, -kToastDistanceM});
                    toastLayer.next = extLayerSettings ? &uiLayerSettings : nullptr;
                    toastLayer.layerFlags = XR_COMPOSITION_LAYER_BLEND_TEXTURE_SOURCE_ALPHA_BIT;
                    toastLayer.eyeVisibility = XR_EYE_VISIBILITY_BOTH;
                    toastLayer.space = viewSpace;
                    toastLayer.subImage.swapchain = toastSwapchain.handle;
                    toastLayer.subImage.imageRect.offset = {0, 0};
                    toastLayer.subImage.imageRect.extent = {toastSwapchain.width, toastSwapchain.height};
                    toastLayer.subImage.imageArrayIndex = 0;
                    toastLayer.size = {kToastWidthM, kToastHeightM};
                    toastLayer.pose.orientation = {qToast.x, qToast.y, qToast.z, qToast.w};
                    toastLayer.pose.position = {toastOff.x, toastOff.y, toastOff.z};
                    layers.push_back(reinterpret_cast<XrCompositionLayerBaseHeader*>(&toastLayer));
                }
            }
        }

        XrFrameEndInfo endInfo{XR_TYPE_FRAME_END_INFO};
        endInfo.displayTime = frameState.predictedDisplayTime;
        endInfo.environmentBlendMode = XR_ENVIRONMENT_BLEND_MODE_OPAQUE;
        endInfo.layerCount = static_cast<uint32_t>(layers.size());
        endInfo.layers = layers.empty() ? nullptr : layers.data();
        XrResult endRes = xrEndFrame(session, &endInfo);
        if (XR_FAILED(endRes) && !loggedEndFrameErr) {
            loggedEndFrameErr = true;
            LOGE("xrEndFrame failed: %d (layers=%u)", endRes, endInfo.layerCount);
        }
    }

    void cleanup(JNIEnv* env) {
        if (rightAimSpace != XR_NULL_HANDLE) {
            xrDestroySpace(rightAimSpace);
            rightAimSpace = XR_NULL_HANDLE;
        }
        if (actionSet != XR_NULL_HANDLE) {
            xrDestroyActionSet(actionSet);
            actionSet = XR_NULL_HANDLE;
        }
        if (directVideoSwapchain != XR_NULL_HANDLE) {
            xrDestroySwapchain(directVideoSwapchain);
            directVideoSwapchain = XR_NULL_HANDLE;
        }
        if (directSurfaceRef && env) {
            env->DeleteGlobalRef(directSurfaceRef);
            directSurfaceRef = nullptr;
        }
        if (oscSwapchain.handle != XR_NULL_HANDLE) {
            xrDestroySwapchain(oscSwapchain.handle);
            oscSwapchain.handle = XR_NULL_HANDLE;
        }
        if (toastSwapchain.handle != XR_NULL_HANDLE) {
            xrDestroySwapchain(toastSwapchain.handle);
            toastSwapchain.handle = XR_NULL_HANDLE;
        }
        if (subSwapchain.handle != XR_NULL_HANDLE) {
            xrDestroySwapchain(subSwapchain.handle);
            subSwapchain.handle = XR_NULL_HANDLE;
        }
        for (auto& sc : eyeSwapchains) {
            if (sc.handle != XR_NULL_HANDLE) xrDestroySwapchain(sc.handle);
        }
        eyeSwapchains.clear();
        if (localSpace != XR_NULL_HANDLE) {
            xrDestroySpace(localSpace);
            localSpace = XR_NULL_HANDLE;
        }
        if (viewSpace != XR_NULL_HANDLE) {
            xrDestroySpace(viewSpace);
            viewSpace = XR_NULL_HANDLE;
        }
        if (rightHandTracker != XR_NULL_HANDLE && pfnDestroyHandTracker) {
            pfnDestroyHandTracker(rightHandTracker);
            rightHandTracker = XR_NULL_HANDLE;
        }
        if (session != XR_NULL_HANDLE) {
            xrDestroySession(session);
            session = XR_NULL_HANDLE;
        }
        if (instance != XR_NULL_HANDLE) {
            xrDestroyInstance(instance);
            instance = XR_NULL_HANDLE;
        }

        destroyMesh(hemiMesh);
        destroyMesh(sphereMesh);
        destroyMesh(flatMesh);
        if (laserIbo) glDeleteBuffers(1, &laserIbo);
        if (laserVbo) glDeleteBuffers(1, &laserVbo);
        if (laserVao) glDeleteVertexArrays(1, &laserVao);
        if (laserProgram) glDeleteProgram(laserProgram);
        if (eyeFbo) glDeleteFramebuffers(1, &eyeFbo);
        if (videoTexId) glDeleteTextures(1, &videoTexId);
        if (program) glDeleteProgram(program);

        if (eglDisplay != EGL_NO_DISPLAY) {
            eglMakeCurrent(eglDisplay, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
            if (eglSurface != EGL_NO_SURFACE) eglDestroySurface(eglDisplay, eglSurface);
            if (eglContext != EGL_NO_CONTEXT) eglDestroyContext(eglDisplay, eglContext);
            eglTerminate(eglDisplay);
            eglDisplay = EGL_NO_DISPLAY;
            eglSurface = EGL_NO_SURFACE;
            eglContext = EGL_NO_CONTEXT;
        }
    }

    void runLoop() {
        setpriority(PRIO_PROCESS, 0, -4);

        JNIEnv* env = nullptr;
        if (vm->AttachCurrentThread(&env, nullptr) != JNI_OK || !env) {
            LOGE("Failed to attach render thread to JVM");
            return;
        }

        if (initEgl() && initGl() && initOpenXr(env)) {
            env->CallVoidMethod(
                activityRef,
                midOnVideoSurfacesReady,
                static_cast<jint>(videoTexId),
                directSurfaceRef);
            checkAndClearJniException(env, "onVideoSurfacesReady");

            jfloatArray texMatrixArr = env->NewFloatArray(16);
            float texMatrix[16];
            mat4Identity(texMatrix);
            env->SetFloatArrayRegion(texMatrixArr, 0, 16, texMatrix);

            lastFrameTime = std::chrono::steady_clock::now();
            while (!stopRequested.load() && !exitRequestedByXr) {
                pollEvents();
                if (!sessionRunning) {
                    std::this_thread::sleep_for(std::chrono::milliseconds(16));
                    continue;
                }
                renderFrame(env, texMatrixArr, texMatrix);
            }
            env->DeleteLocalRef(texMatrixArr);
            if (exitRequestedByXr && !stopRequested.load()) {
                notifyAction(env, kActionXrQuit, 0.0f);
            }
        } else {
            LOGE("VR engine initialization failed; exiting VR activity");
            if (!stopRequested.load()) {
                notifyAction(env, kActionXrQuit, 0.0f);
            }
        }

        cleanup(env);
        vm->DetachCurrentThread();
        LOGI("VR render thread exited cleanly");
    }
};

} // namespace

extern "C" {

JNIEXPORT jlong JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeStart(
    JNIEnv* env,
    jobject /* thiz */,
    jobject activity) {
    auto* engine = new VrEngine();
    env->GetJavaVM(&engine->vm);
    engine->activityRef = env->NewGlobalRef(activity);

    jclass cls = env->GetObjectClass(activity);
    engine->midOnVideoSurfacesReady = env->GetMethodID(
        cls, "onVideoSurfacesReady", "(ILandroid/view/Surface;)V");
    engine->midUpdateVideoFrame = env->GetMethodID(cls, "updateVideoFrame", "([F)Z");
    engine->midOnVrAction = env->GetMethodID(cls, "onVrAction", "(IF)V");
    engine->midOnVrPointer = env->GetMethodID(cls, "onVrPointer", "(ZFFZZZ)V");
    env->DeleteLocalRef(cls);

    if (!engine->midOnVideoSurfacesReady || !engine->midUpdateVideoFrame ||
        !engine->midOnVrAction || !engine->midOnVrPointer) {
        LOGE("Failed to resolve VrPlayerActivity callback methods");
        env->DeleteGlobalRef(engine->activityRef);
        delete engine;
        return 0L;
    }

    engine->renderThread = std::thread([engine]() { engine->runLoop(); });
    return reinterpret_cast<jlong>(engine);
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeStop(
    JNIEnv* env,
    jobject /* thiz */,
    jlong handle) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->stopRequested.store(true);
    if (engine->renderThread.joinable()) {
        engine->renderThread.join();
    }
    if (engine->activityRef) {
        env->DeleteGlobalRef(engine->activityRef);
        engine->activityRef = nullptr;
    }
    delete engine;
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeSetDirectVideoReady(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle,
    jboolean ready,
    jint width,
    jint height) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->directVideoReady.store(ready == JNI_TRUE);
    if (width > 0 && height > 0) {
        engine->videoAspect.store(static_cast<float>(width) / static_cast<float>(height));
        engine->pendingDirectW.store(width);
        engine->pendingDirectH.store(height);
    }
}

JNIEXPORT jboolean JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeIsDirectCompositorSupported(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle) {
    if (handle == 0L) return JNI_FALSE;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    return (engine->directVideoSwapchain != XR_NULL_HANDLE) ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeUpdateSubBitmap(
    JNIEnv* env,
    jobject /* thiz */,
    jlong handle,
    jobject rgbaBuffer,
    jint width,
    jint height,
    jboolean visible) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->subVisible.store(visible == JNI_TRUE);
    if (!rgbaBuffer || width <= 0 || height <= 0) return;

    void* ptr = env->GetDirectBufferAddress(rgbaBuffer);
    jlong cap = env->GetDirectBufferCapacity(rgbaBuffer);
    size_t needed = static_cast<size_t>(width) * static_cast<size_t>(height) * 4;
    if (!ptr || cap < static_cast<jlong>(needed)) return;

    std::lock_guard<std::mutex> lock(engine->subMutex);
    engine->subPixels.resize(needed);
    std::memcpy(engine->subPixels.data(), ptr, needed);
    engine->subW = width;
    engine->subH = height;
    engine->subDirty = true;
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeUpdateToastBitmap(
    JNIEnv* env,
    jobject /* thiz */,
    jlong handle,
    jobject rgbaBuffer,
    jint width,
    jint height,
    jboolean visible) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->toastVisible.store(visible == JNI_TRUE);
    if (!rgbaBuffer || width <= 0 || height <= 0) return;

    void* ptr = env->GetDirectBufferAddress(rgbaBuffer);
    jlong cap = env->GetDirectBufferCapacity(rgbaBuffer);
    size_t needed = static_cast<size_t>(width) * static_cast<size_t>(height) * 4;
    if (!ptr || cap < static_cast<jlong>(needed)) return;

    std::lock_guard<std::mutex> lock(engine->toastMutex);
    engine->toastPixels.resize(needed);
    std::memcpy(engine->toastPixels.data(), ptr, needed);
    engine->toastW = width;
    engine->toastH = height;
    engine->toastDirty = true;
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeUpdateOscBitmap(
    JNIEnv* env,
    jobject /* thiz */,
    jlong handle,
    jobject rgbaBuffer,
    jint width,
    jint height) {
    if (handle == 0L || !rgbaBuffer || width <= 0 || height <= 0) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    void* ptr = env->GetDirectBufferAddress(rgbaBuffer);
    jlong cap = env->GetDirectBufferCapacity(rgbaBuffer);
    size_t needed = static_cast<size_t>(width) * static_cast<size_t>(height) * 4;
    if (!ptr || cap < static_cast<jlong>(needed)) return;

    std::lock_guard<std::mutex> lock(engine->oscMutex);
    engine->oscPixels.resize(needed);
    std::memcpy(engine->oscPixels.data(), ptr, needed);
    engine->oscW = width;
    engine->oscH = height;
    engine->oscDirty = true;
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeSetOscVisible(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle,
    jboolean visible) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    bool next = (visible == JNI_TRUE);
    bool prev = engine->oscVisible.exchange(next);
    if (next && !prev) {
        engine->oscAnchorRequested.store(true);
    }
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeSetDisplayConfig(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle,
    jint projectionType,
    jint stereoMode,
    jfloat subDistanceM,
    jfloat subPitchDeg,
    jboolean headFollow) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->projectionType.store(std::clamp(projectionType, 0, 5));
    engine->stereoMode.store(std::clamp(stereoMode, 0, 3));
    engine->subDistanceM.store(std::clamp(subDistanceM, kMinSubDistM, kMaxSubDistM));
    engine->subPitchDeg.store(std::clamp(subPitchDeg, -35.0f, 10.0f));
    engine->headFollow.store(headFollow == JNI_TRUE);
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeSetQualityFilter(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle,
    jint filterMode) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->qualityFilter.store(std::clamp(filterMode, 0, 3));
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeSetSubEyeMode(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle,
    jint eyeMode) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->subEyeMode.store(std::clamp(eyeMode, 0, 2));
}

JNIEXPORT void JNICALL
Java_com_snapsub_android_vr_VrNativeBridge_nativeRecenter(
    JNIEnv* /* env */,
    jobject /* thiz */,
    jlong handle) {
    if (handle == 0L) return;
    auto* engine = reinterpret_cast<VrEngine*>(handle);
    engine->recenterRequested.store(true);
}

} // extern "C"
