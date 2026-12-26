package io.syren.music

import android.app.PendingIntent
import android.content.Intent
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

/** Играет в фоне и показывает управление в шторке и на экране блокировки. */
@OptIn(UnstableApi::class)
class PlaybackService : MediaSessionService() {
  private var session: MediaSession? = null
  private var crossfade: Crossfade? = null

  override fun onCreate() {
    super.onCreate()
    // При первом запуске разбор плеера YouTube на телефоне может идти долго.
    val http = DefaultHttpDataSource.Factory().setConnectTimeoutMs(15_000).setReadTimeoutMs(120_000)
    val audio = AudioAttributes.Builder()
      .setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build()
    val player = ExoPlayer.Builder(this, EqualizedRenderers(this))
      .setMediaSourceFactory(DefaultMediaSourceFactory(http))
      .setAudioAttributes(audio, true)
      .setHandleAudioBecomingNoisy(true)
      .setWakeMode(C.WAKE_MODE_NETWORK)
      .build()
    val tail = ExoPlayer.Builder(this, EqualizedRenderers(this))
      .setMediaSourceFactory(DefaultMediaSourceFactory(http))
      .setAudioAttributes(audio, false)
      .build()
    crossfade = Crossfade(player, tail)
    val open = PendingIntent.getActivity(
      this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
    )
    session = MediaSession.Builder(this, player).setSessionActivity(open).setCallback(Callback()).build()
  }

  override fun onGetSession(controller: MediaSession.ControllerInfo) = session

  override fun onTaskRemoved(rootIntent: Intent?) {
    // Смахнули приложение: локальный сервер живёт в нём же, поэтому останавливаемся.
    pauseAllPlayersAndStopSelf()
  }

  override fun onDestroy() {
    crossfade?.release()
    crossfade = null
    session?.run { player.release(); release() }
    session = null
    super.onDestroy()
  }

  private inner class Callback : MediaSession.Callback {
    override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult =
      if (controller.packageName == packageName || controller.isTrusted) super.onConnect(session, controller)
      else MediaSession.ConnectionResult.reject()

    override fun onAddMediaItems(
      session: MediaSession, controller: MediaSession.ControllerInfo, items: MutableList<MediaItem>
    ): ListenableFuture<MutableList<MediaItem>> {
      // Адреса принимаем только от самого приложения.
      if (controller.packageName != packageName) return Futures.immediateFuture(mutableListOf())
      return Futures.immediateFuture(items.map {
        it.buildUpon().setUri(it.requestMetadata.mediaUri).build()
      }.toMutableList())
    }
  }
}
