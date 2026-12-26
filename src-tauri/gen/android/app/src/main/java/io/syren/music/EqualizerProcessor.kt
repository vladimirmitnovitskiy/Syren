package io.syren.music

import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import java.nio.ByteBuffer

/** Подключает эквалайзер к плееру. Работает всегда, поэтому настройки слышны сразу, без перезапуска трека. */
@OptIn(UnstableApi::class)
class EqualizerProcessor : BaseAudioProcessor() {
  private var equalizer: Equalizer? = null
  private var samples = ShortArray(0)

  override fun onConfigure(format: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat {
    if (format.encoding != C.ENCODING_PCM_16BIT) return AudioProcessor.AudioFormat.NOT_SET
    equalizer = Equalizer(format.sampleRate, format.channelCount)
    return format
  }

  override fun queueInput(input: ByteBuffer) {
    val bytes = input.remaining()
    if (bytes == 0) return
    val output = replaceOutputBuffer(bytes)
    val gains = Equalizer.gains
    if (gains.isEmpty()) {
      output.put(input)
    } else {
      val count = bytes / 2
      if (samples.size < count) samples = ShortArray(count)
      input.asShortBuffer().get(samples, 0, count)
      equalizer?.process(samples, count, gains)
      output.asShortBuffer().put(samples, 0, count)
      input.position(input.limit())
      output.position(output.position() + bytes)
    }
    output.flip()
  }
}

@OptIn(UnstableApi::class)
class EqualizedRenderers(context: Context) : DefaultRenderersFactory(context) {
  override fun buildAudioSink(context: Context, enableFloatOutput: Boolean, enableAudioOutputPlaybackParams: Boolean): AudioSink =
    DefaultAudioSink.Builder(context).setAudioProcessors(arrayOf(EqualizerProcessor())).build()
}
