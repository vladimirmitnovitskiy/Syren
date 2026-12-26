package io.syren.music

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.sin
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test

class EqualizerTest {
  /** На сколько дБ изменилась громкость тона `hz` в левом канале; правый канал молчит. */
  private fun change(hz: Int, gains: FloatArray): Double {
    val rate = 44100
    val s = ShortArray(rate * 2) { i -> if (i % 2 == 0) (8000 * sin(2 * PI * hz * (i / 2) / rate)).toInt().toShort() else 0 }
    Equalizer(rate, 2).process(s, s.size, gains)
    val left = (rate / 2 until rate).maxOf { abs(s[it * 2].toInt()) }
    assertEquals("каналы не смешиваются", 0, (0 until rate).maxOf { abs(s[it * 2 + 1].toInt()) })
    return 20 * log10(left / 8000.0)
  }

  private fun only(band: Int, gain: Float) = FloatArray(10).also { it[band] = gain }

  @Test fun boostsAndCuts() {
    // Усиление на 6 дБ вместе с защитным приглушением: сама полоса на месте, остальное тише на 6.
    assertEquals(0.0, change(1000, only(5, 6f)), 0.2)
    assertEquals(-6.0, change(62, only(5, 6f)), 0.3)
    assertEquals(-9.0, change(125, only(2, -9f)), 0.3)
    assertEquals(0.0, change(8000, only(2, -9f)), 0.3)
  }

  @Test fun flatChangesNothing() {
    val s = ShortArray(1000) { (it * 37 % 2000 - 1000).toShort() }
    val copy = s.copyOf()
    Equalizer(48000, 2).process(s, s.size, FloatArray(10))
    assertArrayEquals(copy, s)
  }

  @Test fun loudInputDoesNotWrap() {
    val s = ShortArray(4000) { if (it / 40 % 2 == 0) 32767 else -32768 }
    Equalizer(44100, 1).process(s, s.size, FloatArray(10) { 12f })
    assert((1 until s.size).none { s[it] == 32767.toShort() && s[it - 1] == (-32768).toShort() && it % 40 != 0 })
  }
}
