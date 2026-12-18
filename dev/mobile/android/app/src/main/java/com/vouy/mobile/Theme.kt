package com.vouy.mobile

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

enum class VouyPreset(val label: String, val darkOverride: Boolean?) {
    Paper("Paper", false),
    Graphite("Graphite", true),
    Midnight("Midnight", true),
    Sky("Sky", false),
    Sage("Sage", false),
    Linen("Linen", false)
}

@Immutable
data class VouyPalette(
    val canvas: Color,
    val surface: Color,
    val bubble: Color,
    val composer: Color,
    val field: Color,
    val selected: Color,
    val text: Color,
    val soft: Color,
    val muted: Color,
    val faint: Color,
    val accent: Color,
    val onAccent: Color,
    val washPrimary: Color,
    val washSecondary: Color,
    val washTertiary: Color,
    val danger: Color,
    val isDark: Boolean
)

val LocalVouyPalette = staticCompositionLocalOf { resolvePalette(false, VouyPreset.Paper) }

fun resolvePalette(systemDark: Boolean, preset: VouyPreset): VouyPalette {
    val dark = preset.darkOverride ?: systemDark
    return when (preset) {
        VouyPreset.Midnight -> VouyPalette(
            canvas = Color(0xFF0A0E17),
            surface = Color(0xFF121824),
            bubble = Color(0xFF171F2E),
            composer = Color(0xFF151C2A),
            field = Color(0xFF1B2333),
            selected = Color(0x1CFFFFFF),
            text = Color(0xFFF0F4FA),
            soft = Color(0xFFD6DFEE),
            muted = Color(0xFF8F9BB0),
            faint = Color(0xFF5F6B80),
            accent = Color(0xFF58A6FF),
            onAccent = Color(0xFF08101C),
            washPrimary = Color(0xFF1E3FD8),
            washSecondary = Color(0xFF38BDF8),
            washTertiary = Color(0xFF58A6FF),
            danger = Color(0xFFF87171),
            isDark = true
        )
        VouyPreset.Sky -> VouyPalette(
            canvas = Color(0xFFF4F8FD),
            surface = Color(0xFFEAF1FA),
            bubble = Color(0xFFE7EFF9),
            composer = Color(0xFFE9F0FA),
            field = Color(0xFFE3ECF8),
            selected = Color(0x170F1B2D),
            text = Color(0xFF0F1B2D),
            soft = Color(0xFF263449),
            muted = Color(0xFF5B6B82),
            faint = Color(0xFF8A99AE),
            accent = Color(0xFF2563EB),
            onAccent = Color.White,
            washPrimary = Color(0xFF2563EB),
            washSecondary = Color(0xFF38BDF8),
            washTertiary = Color(0xFFA5D8FF),
            danger = Color(0xFFDC2626),
            isDark = false
        )
        VouyPreset.Sage -> VouyPalette(
            canvas = Color(0xFFF3F8F4),
            surface = Color(0xFFE9F1EB),
            bubble = Color(0xFFE7EFE9),
            composer = Color(0xFFE8F0EA),
            field = Color(0xFFE2ECE5),
            selected = Color(0x17122218),
            text = Color(0xFF122218),
            soft = Color(0xFF243A2C),
            muted = Color(0xFF5B7163),
            faint = Color(0xFF879D8F),
            accent = Color(0xFF16804A),
            onAccent = Color.White,
            washPrimary = Color(0xFF1E3FD8),
            washSecondary = Color(0xFF38BDF8),
            washTertiary = Color(0xFFA5D8FF),
            danger = Color(0xFFDC2626),
            isDark = false
        )
        VouyPreset.Linen -> VouyPalette(
            canvas = Color(0xFFF8F5EF),
            surface = Color(0xFFEFEAE1),
            bubble = Color(0xFFEDE8DE),
            composer = Color(0xFFEEE9DF),
            field = Color(0xFFE9E3D8),
            selected = Color(0x171F1914),
            text = Color(0xFF1F1914),
            soft = Color(0xFF382E26),
            muted = Color(0xFF706459),
            faint = Color(0xFF9C8F82),
            accent = Color(0xFFC2591A),
            onAccent = Color.White,
            washPrimary = Color(0xFF1E3FD8),
            washSecondary = Color(0xFF38BDF8),
            washTertiary = Color(0xFFA5D8FF),
            danger = Color(0xFFDC2626),
            isDark = false
        )
        VouyPreset.Graphite, VouyPreset.Paper -> if (dark) {
            VouyPalette(
                canvas = Color(0xFF0A0A0A),
                surface = Color(0xFF151515),
                bubble = Color(0xFF1C1C1C),
                composer = Color(0xFF181818),
                field = Color(0xFF1F1F1F),
                selected = Color(0x1DFFFFFF),
                text = Color(0xFFF2F2F2),
                soft = Color(0xFFDADADA),
                muted = Color(0xFF9A9A9A),
                faint = Color(0xFF6C6C6C),
                accent = Color(0xFFF2F2F2),
                onAccent = Color(0xFF0A0A0A),
                washPrimary = Color(0xFF1E3FD8),
                washSecondary = Color(0xFF38BDF8),
                washTertiary = Color(0xFFA5D8FF),
                danger = Color(0xFFF87171),
                isDark = true
            )
        } else {
            VouyPalette(
                canvas = Color(0xFFFFFFFF),
                surface = Color(0xFFF4F4F4),
                bubble = Color(0xFFF1F1F1),
                composer = Color(0xFFF3F3F3),
                field = Color(0xFFEFEFEF),
                selected = Color(0x18000000),
                text = Color(0xFF111111),
                soft = Color(0xFF2A2A2A),
                muted = Color(0xFF6E6E6E),
                faint = Color(0xFF9B9B9B),
                accent = Color(0xFF111111),
                onAccent = Color.White,
                washPrimary = Color(0xFF1E3FD8),
                washSecondary = Color(0xFF38BDF8),
                washTertiary = Color(0xFFA5D8FF),
                danger = Color(0xFFDC2626),
                isDark = false
            )
        }
    }
}

@Composable
fun VouyTheme(
    preset: VouyPreset,
    content: @Composable () -> Unit
) {
    val palette = resolvePalette(isSystemInDarkTheme(), preset)
    val scheme = if (palette.isDark) {
        darkColorScheme(
            background = palette.canvas,
            surface = palette.surface,
            primary = palette.accent,
            onPrimary = palette.onAccent,
            onBackground = palette.text,
            onSurface = palette.text
        )
    } else {
        lightColorScheme(
            background = palette.canvas,
            surface = palette.surface,
            primary = palette.accent,
            onPrimary = palette.onAccent,
            onBackground = palette.text,
            onSurface = palette.text
        )
    }

    CompositionLocalProvider(LocalVouyPalette provides palette) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}

/**
 * Soft animated blue/accent sky wash matching the desktop Vouy Home backdrop.
 * Zero harsh edges, zero shadows, fades smoothly into canvas.
 */
@Composable
fun AnimatedSkyWash(palette: VouyPalette) {
    val transition = rememberInfiniteTransition(label = "sky-wash")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = (2f * PI).toFloat(),
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 16000, easing = LinearEasing),
            repeatMode = RepeatMode.Restart
        ),
        label = "sky-phase"
    )

    Canvas(modifier = Modifier.fillMaxSize()) {
        drawRect(color = palette.canvas)

        val dx = sin(phase) * size.width * 0.12f
        val dy = cos(phase * 0.8f) * size.height * 0.04f

        val leftCenter = Offset(size.width * 0.28f + dx, size.height * 0.10f + dy)
        drawRect(
            brush = Brush.radialGradient(
                colors = listOf(
                    palette.washSecondary.copy(alpha = if (palette.isDark) 0.24f else 0.20f),
                    palette.washPrimary.copy(alpha = if (palette.isDark) 0.16f else 0.11f),
                    palette.canvas.copy(alpha = 0f)
                ),
                center = leftCenter,
                radius = size.width * 0.90f
            )
        )

        val rightCenter = Offset(size.width * 0.76f - dx * 0.8f, size.height * 0.13f - dy * 0.6f)
        drawRect(
            brush = Brush.radialGradient(
                colors = listOf(
                    palette.washTertiary.copy(alpha = if (palette.isDark) 0.18f else 0.26f),
                    palette.washSecondary.copy(alpha = if (palette.isDark) 0.09f else 0.08f),
                    palette.canvas.copy(alpha = 0f)
                ),
                center = rightCenter,
                radius = size.width * 0.82f
            )
        )

        drawRect(
            brush = Brush.verticalGradient(
                colors = listOf(
                    palette.canvas.copy(alpha = 0f),
                    palette.canvas.copy(alpha = 0.70f),
                    palette.canvas
                ),
                startY = size.height * 0.16f,
                endY = size.height * 0.62f
            )
        )
    }
}
