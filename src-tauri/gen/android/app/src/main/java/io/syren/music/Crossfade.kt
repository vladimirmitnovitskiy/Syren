package io.syren.music

import android.os.Handler
import android.os.Looper
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.min
import kotlin.math.sin

/**
 * Плавный переход: конец песни доигрывает второй плеер (`tail`), а основной в это время уже начинает
 * следующую. Очередь и уведомление всегда связаны только с основным.
 */
class Crossfade(private val main: ExoPlayer, private val tail: ExoPlayer) : Player.Listener {
  private enum class Step { IDLE, LOADING, ALIGNED, FADING }

  private val handler = Handler(Looper.getMainLooper())
  private val tick = Runnable { update() }
  private var step = Step.IDLE
  private var ownSeek = false
  private var length = 0L
  private var tailFrom = 0L

  init {
    main.addListener(this)
    update()
  }

  fun release() {
    handler.removeCallbacks(tick)
    main.removeListener(this)
    tail.release()
  }

  private fun update() {
    if (step == Step.FADING) fade() else watch()
    handler.removeCallbacks(tick)
    handler.postDelayed(tick, if (step == Step.IDLE) 500 else 40)
  }

  /** Ждёт конца песни и заранее готовит её хвост. */
  private fun watch() {
    val fade = fadeMs
    val duration = main.duration
    val possible = fade > 0 && main.isPlaying && duration != C.TIME_UNSET && duration > fade * 3 &&
      main.repeatMode != Player.REPEAT_MODE_ONE && main.hasNextMediaItem()
    if (!possible) return reset()
    val left = duration - main.currentPosition
    when (step) {
      Step.IDLE -> if (left in fade + LEAD..fade + PREPARE) {
        tail.setMediaItem(main.currentMediaItem ?: return, duration - fade - LEAD)
        tail.volume = 0f
        tail.playWhenReady = false
        tail.prepare()
        step = Step.LOADING
      }
      // Хвост запускаем беззвучно чуть раньше, чтобы при подмене не было паузы.
      Step.LOADING -> when {
        left > fade + PREPARE || left < fade / 2 -> reset()
        left <= fade + LEAD && tail.playbackState == Player.STATE_READY -> {
          tail.play()
          step = Step.ALIGNED
        }
      }
      Step.ALIGNED -> if (left <= fade && tail.isPlaying) swap(min(fade, left))
      Step.FADING -> {}
    }
  }

  private fun swap(ms: Long) {
    length = ms
    tailFrom = tail.currentPosition
    tail.volume = 1f
    main.volume = 0f
    ownSeek = true
    main.seekToNextMediaItem()
    ownSeek = false
    step = Step.FADING
  }

  private fun fade() {
    val out = (tail.currentPosition - tailFrom).toDouble() / length
    val tailDone = out >= 1 || tail.playbackState == Player.STATE_ENDED || tail.playbackState == Player.STATE_IDLE
    val into = main.currentPosition.toDouble() / length
    // Новая песня могла начаться позже из-за загрузки, поэтому её громкость растёт по её же времени.
    main.volume = sin(into.coerceIn(0.0, 1.0) * PI / 2).toFloat()
    tail.volume = if (tailDone) 0f else cos(out.coerceIn(0.0, 1.0) * PI / 2).toFloat()
    if (tailDone && into >= 1) reset()
  }

  private fun reset() {
    if (step == Step.IDLE) return
    step = Step.IDLE
    tail.stop()
    tail.clearMediaItems()
    main.volume = 1f
  }

  override fun onPositionDiscontinuity(old: Player.PositionInfo, new: Player.PositionInfo, reason: Int) {
    // Перемотали или выбрали другую песню вручную: переход больше не нужен.
    if (reason == Player.DISCONTINUITY_REASON_SEEK && !ownSeek) reset()
  }

  override fun onMediaItemTransition(item: androidx.media3.common.MediaItem?, reason: Int) {
    // Песня сменилась без нас: подготовленный хвост относится к прежней.
    if (!ownSeek) reset()
  }

  override fun onPlayWhenReadyChanged(play: Boolean, reason: Int) = follow()

  override fun onPlaybackSuppressionReasonChanged(reason: Int) = follow()

  /** Пауза, звонок и отключённые наушники останавливают обе песни. */
  private fun follow() {
    if (step != Step.FADING) return
    tail.playWhenReady = main.playWhenReady && main.playbackSuppressionReason == Player.PLAYBACK_SUPPRESSION_REASON_NONE
  }

  companion object {
    /** За сколько до перехода начинать загрузку хвоста. */
    private const val PREPARE = 12_000L
    private const val LEAD = 400L

    /** Длительность перехода из настроек, 0 — выключен. */
    @Volatile var fadeMs = 0L
  }
}
