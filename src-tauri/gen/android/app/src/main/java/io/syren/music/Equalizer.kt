package io.syren.music

import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

/** Десятиполосный эквалайзер. Считает так же, как фильтры `peaking` в браузере, поэтому на ПК и телефоне звук одинаков. */
class Equalizer(private val rate: Int, private val channels: Int) {
  private var applied: FloatArray? = null
  private var preamp = 1.0
  // Для каждой включённой полосы: b0, b1, b2, a1, a2.
  private var filters = emptyArray<DoubleArray>()
  private var memory = Array(0) { DoubleArray(0) }

  /** Обрабатывает отсчёты на месте. `gains` — усиление полос в дБ. */
  fun process(samples: ShortArray, count: Int, gains: FloatArray) {
    if (gains !== applied) prepare(gains)
    if (filters.isEmpty()) return
    for (i in 0 until count) {
      val c = i % channels
      var x = samples[i] * preamp
      for (f in filters.indices) {
        val k = filters[f]
        val m = memory[f]
        val y = k[0] * x + m[2 * c]
        m[2 * c] = k[1] * x - k[3] * y + m[2 * c + 1]
        m[2 * c + 1] = k[2] * x - k[4] * y
        x = y
      }
      samples[i] = x.roundToInt().coerceIn(-32768, 32767).toShort()
    }
  }

  private fun prepare(gains: FloatArray) {
    applied = gains
    // Настолько же приглушаем всё, чтобы усиленные полосы не хрипели.
    preamp = 10.0.pow(-max(0f, gains.maxOrNull() ?: 0f) / 20.0)
    filters = gains.take(BANDS.size).withIndex()
      .filter { (i, g) -> g != 0f && BANDS[i] < rate / 2 }
      .map { (i, g) ->
        val a = 10.0.pow(g / 40.0)
        val w = 2 * PI * BANDS[i] / rate
        val alpha = sin(w) / (2 * Q)
        val a0 = 1 + alpha / a
        doubleArrayOf((1 + alpha * a) / a0, -2 * cos(w) / a0, (1 - alpha * a) / a0, -2 * cos(w) / a0, (1 - alpha / a) / a0)
      }.toTypedArray()
    memory = Array(filters.size) { DoubleArray(2 * channels) }
  }

  companion object {
    val BANDS = intArrayOf(31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000)
    private const val Q = 1.41

    /** Настройка пользователя; пустой массив — выключен. */
    @Volatile var gains = FloatArray(0)
  }
}
