package io.syren.music

import android.app.Activity
import android.content.ComponentName
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.MediaStore
import android.provider.Settings
import android.webkit.CookieManager
import androidx.activity.result.ActivityResult
import androidx.browser.customtabs.CustomTabsIntent
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.common.util.concurrent.ListenableFuture
import java.io.File
import kotlin.concurrent.thread

@InvokeArg
class Item {
  var id: String = ""
  var title: String = ""
  var artist: String = ""
  var duration: Int? = null
  var thumb: String? = null
  var url: String = ""

  fun toMedia(): MediaItem {
    val meta = MediaMetadata.Builder().setTitle(title).setArtist(artist)
    thumb?.let { meta.setArtworkUri(Uri.parse(it)) }
    return MediaItem.Builder().setMediaId(id).setMediaMetadata(meta.build())
      .setRequestMetadata(MediaItem.RequestMetadata.Builder().setMediaUri(Uri.parse(url)).build())
      .build()
  }
}

@InvokeArg
class QueueArgs {
  var items: List<Item> = listOf()
  var index: Int = 0
  var play: Boolean = false
}

@InvokeArg
class JumpArgs { var index: Int = 0 }

@InvokeArg
class SeekArgs { var pos: Long = 0 }

@InvokeArg
class ExportArgs {
  var path: String = ""
  var name: String = ""
}

@InvokeArg
class SoundArgs {
  var fade: Int = 0
  var level: Boolean = true
  var eq: List<Float> = listOf()
}

@InvokeArg
class UrlArgs { var url: String = "" }

@InvokeArg
class RepeatArgs { var mode: String = "off" }

@TauriPlugin
class NativePlugin(private val first: Activity) : Plugin(first) {
  private val activity: Activity get() = MainActivity.current.get() ?: first
  private var future: ListenableFuture<MediaController>? = null
  private var errors = 0

  /** Выполняет действие на главном потоке, когда связь с сервисом готова. */
  private fun withPlayer(invoke: Invoke, action: (MediaController) -> JSObject?) {
    activity.runOnUiThread {
      val f = future ?: connect().also { future = it }
      f.addListener({
        try {
          invoke.resolve(action(f.get()) ?: JSObject())
        } catch (e: Exception) {
          invoke.reject("Плеер не отвечает: ${e.message}")
        }
      }, ContextCompat.getMainExecutor(activity))
    }
  }

  private fun connect(): ListenableFuture<MediaController> {
    val token = SessionToken(activity, ComponentName(activity, PlaybackService::class.java))
    val f = MediaController.Builder(activity.applicationContext, token)
      .setListener(object : MediaController.Listener {
        override fun onDisconnected(controller: MediaController) { future = null }
      }).buildAsync()
    f.addListener({
      try {
        f.get().addListener(object : Player.Listener {
          override fun onPlayerError(error: PlaybackException) { errors++ }
        })
      } catch (_: Exception) { future = null }
    }, ContextCompat.getMainExecutor(activity))
    return f
  }

  @Command
  fun load(invoke: Invoke) {
    val a = invoke.parseArgs(QueueArgs::class.java)
    withPlayer(invoke) { p ->
      p.setMediaItems(a.items.map { it.toMedia() }, a.index, 0)
      p.playWhenReady = a.play
      if (a.play) p.prepare()
      null
    }
  }

  /** Меняет очередь вокруг текущего трека, не прерывая его. */
  @Command
  fun sync(invoke: Invoke) {
    val a = invoke.parseArgs(QueueArgs::class.java)
    withPlayer(invoke) { p ->
      val id = p.currentMediaItem?.mediaId
      val at = if (a.items.getOrNull(a.index)?.id == id) a.index else a.items.indexOfFirst { it.id == id }
      if (at >= 0) {
        val media = a.items.map { it.toMedia() }
        p.removeMediaItems(p.currentMediaItemIndex + 1, p.mediaItemCount)
        p.removeMediaItems(0, p.currentMediaItemIndex)
        p.addMediaItems(1, media.drop(at + 1))
        p.addMediaItems(0, media.take(at))
      }
      null
    }
  }

  @Command
  fun jump(invoke: Invoke) {
    val a = invoke.parseArgs(JumpArgs::class.java)
    withPlayer(invoke) { p ->
      if (a.index in 0 until p.mediaItemCount) {
        p.seekTo(a.index, 0)
        p.prepare()
        p.play()
      }
      null
    }
  }

  @Command
  fun toggle(invoke: Invoke) = withPlayer(invoke) { p ->
    if (p.playWhenReady && p.playbackState != Player.STATE_IDLE && p.playbackState != Player.STATE_ENDED) {
      p.pause()
    } else {
      if (p.playbackState == Player.STATE_ENDED) p.seekToDefaultPosition()
      p.prepare()
      p.play()
    }
    null
  }

  @Command
  fun seek(invoke: Invoke) {
    val a = invoke.parseArgs(SeekArgs::class.java)
    withPlayer(invoke) { p -> p.seekTo(a.pos); null }
  }

  @Command
  fun sound(invoke: Invoke) {
    val a = invoke.parseArgs(SoundArgs::class.java)
    Crossfade.fadeMs = a.fade.coerceIn(0, 12) * 1000L
    Crossfade.level = a.level
    Equalizer.gains = a.eq.map { it.coerceIn(-12f, 12f) }.toFloatArray()
    invoke.resolve()
  }

  @Command
  fun repeat(invoke: Invoke) {
    val a = invoke.parseArgs(RepeatArgs::class.java)
    withPlayer(invoke) { p ->
      p.repeatMode = when (a.mode) {
        "one" -> Player.REPEAT_MODE_ONE
        "all" -> Player.REPEAT_MODE_ALL
        else -> Player.REPEAT_MODE_OFF
      }
      null
    }
  }

  @Command
  fun state(invoke: Invoke) = withPlayer(invoke) { p ->
    lastPoll = SystemClock.elapsedRealtime()
    JSObject().apply {
      put("foreign", PlaybackService.foreign)
      put("count", p.mediaItemCount)
      put("index", p.currentMediaItemIndex)
      put("id", p.currentMediaItem?.mediaId ?: "")
      put("playing", p.playWhenReady && p.playbackState != Player.STATE_IDLE && p.playbackState != Player.STATE_ENDED)
      put("waiting", p.playWhenReady && p.playbackState == Player.STATE_BUFFERING)
      put("pos", p.currentPosition)
      put("dur", maxOf(p.duration, 0L))
      put("errors", errors)
    }
  }

  /** Копирует скачанный трек в общую папку «Музыка/Syren». */
  @Command
  fun export(invoke: Invoke) {
    val a = invoke.parseArgs(ExportArgs::class.java)
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return invoke.reject("Нужен Android 10 или новее")
    thread {
      val resolver = activity.contentResolver
      var uri: Uri? = null
      try {
        val values = ContentValues().apply {
          put(MediaStore.Audio.Media.DISPLAY_NAME, a.name)
          put(MediaStore.Audio.Media.MIME_TYPE, if (a.name.endsWith(".webm")) "audio/webm" else "audio/mp4")
          put(MediaStore.Audio.Media.RELATIVE_PATH, "Music/Syren")
          put(MediaStore.Audio.Media.IS_PENDING, 1)
        }
        val target = resolver.insert(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, values) ?: error("нет доступа к памяти")
        uri = target
        resolver.openOutputStream(target)!!.use { out -> File(a.path).inputStream().use { it.copyTo(out) } }
        resolver.update(target, ContentValues().apply { put(MediaStore.Audio.Media.IS_PENDING, 0) }, null, null)
        invoke.resolve()
      } catch (e: Exception) {
        uri?.let { resolver.delete(it, null, null) }
        invoke.reject("Не удалось сохранить: ${e.message}")
      }
    }
  }

  @Command
  fun openUrl(invoke: Invoke) {
    val url = invoke.parseArgs(UrlArgs::class.java).url
    activity.runOnUiThread {
      try {
        // Вкладка поверх плеера: он остаётся в той же задаче, и система реже его останавливает.
        CustomTabsIntent.Builder().build().launchUrl(activity, Uri.parse(url))
        invoke.resolve()
      } catch (e: Exception) {
        invoke.reject("Не удалось открыть браузер")
      }
    }
  }

  /** Открывает установщик Android для скачанного обновления. */
  @Command
  fun install(invoke: Invoke) {
    val a = invoke.parseArgs(ExportArgs::class.java)
    activity.runOnUiThread {
      try {
        if (!activity.packageManager.canRequestPackageInstalls()) {
          activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
          return@runOnUiThread invoke.reject("Разрешите Syren устанавливать приложения и нажмите «Обновить» ещё раз")
        }
        val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", File(a.path))
        activity.startActivity(Intent(Intent.ACTION_VIEW)
          .setDataAndType(uri, "application/vnd.android.package-archive")
          .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
        invoke.resolve()
      } catch (e: Exception) {
        invoke.reject("Не удалось открыть установщик: ${e.message}")
      }
    }
  }

  @Command
  fun bringBack(invoke: Invoke) {
    activity.runOnUiThread {
      try {
        activity.startActivity(Intent(activity, MainActivity::class.java)
          .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
      } catch (_: Exception) { /* вернутся вручную */ }
      invoke.resolve()
    }
  }

  /** Отдаёт очередь, которую включили из машины: дальше её ведёт экран плеера. */
  @Command
  fun adopt(invoke: Invoke) = withPlayer(invoke) { p ->
    JSObject().apply {
      put("items", org.json.JSONArray((0 until p.mediaItemCount).map { PlaybackService.describe(p.getMediaItemAt(it)) }))
      put("index", p.currentMediaItemIndex)
      put("wave", PlaybackService.wave ?: "")
      PlaybackService.foreign = false
      PlaybackService.wave = null
    }
  }

  @Command
  fun login(invoke: Invoke) {
    startActivityForResult(invoke, Intent(activity, LoginActivity::class.java), "loginDone")
  }

  @ActivityCallback
  fun loginDone(invoke: Invoke, result: ActivityResult) {
    val out = JSObject()
    result.data?.getStringExtra("cookies")?.let { out.put("cookies", it) }
    invoke.resolve(out)
  }

  @Command
  fun logout(invoke: Invoke) {
    activity.runOnUiThread {
      CookieManager.getInstance().removeAllCookies { invoke.resolve() }
    }
  }

  companion object {
    /** Когда экран плеера последний раз спрашивал состояние: пока он жив, прослушанное записывает он сам. */
    @Volatile var lastPoll = -10_000L
  }
}
