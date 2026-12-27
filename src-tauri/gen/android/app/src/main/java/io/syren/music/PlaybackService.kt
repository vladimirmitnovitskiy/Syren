package io.syren.music

import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Bundle
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSession.MediaItemsWithStartPosition
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import org.json.JSONArray
import org.json.JSONObject

/** Играет в фоне, показывает управление в шторке и отдаёт разделы плеера машине (Android Auto). */
@OptIn(UnstableApi::class)
class PlaybackService : MediaLibraryService() {
  private var session: MediaLibrarySession? = null
  private var crossfade: Crossfade? = null
  private lateinit var player: ExoPlayer

  override fun onCreate() {
    super.onCreate()
    // При первом запуске разбор плеера YouTube на телефоне может идти долго.
    val http = DefaultHttpDataSource.Factory().setConnectTimeoutMs(15_000).setReadTimeoutMs(120_000)
    val audio = AudioAttributes.Builder()
      .setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build()
    player = ExoPlayer.Builder(this, EqualizedRenderers(this))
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
    player.addListener(Journal())
    val open = PendingIntent.getActivity(
      this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
    )
    session = MediaLibrarySession.Builder(this, player, Callback()).setSessionActivity(open).build()
  }

  override fun onGetSession(controller: MediaSession.ControllerInfo) = session

  override fun onTaskRemoved(rootIntent: Intent?) {
    // Смахнули приложение с телефона. Музыку, включённую из машины, это останавливать не должно.
    if (!foreign) pauseAllPlayersAndStopSelf()
  }

  override fun onDestroy() {
    crossfade?.release()
    crossfade = null
    session?.run { player.release(); release() }
    session = null
    foreign = false
    wave = null
    super.onDestroy()
  }

  /**
   * Объявляет службу играющей ещё до запроса звука. Android 15 и новее иначе не даёт фоновому приложению
   * начать музыку, и в машине песня молча осталась бы на паузе. Потом это же уведомление заменяет плеер.
   */
  private fun announce() {
    if (player.isPlaying) return
    try {
      val channel = NotificationChannelCompat.Builder(CHANNEL, NotificationManagerCompat.IMPORTANCE_LOW).setName("Воспроизведение").build()
      NotificationManagerCompat.from(this).createNotificationChannel(channel)
      val note = NotificationCompat.Builder(this, CHANNEL).setSmallIcon(R.drawable.auto_wave).setContentTitle("Syren").setContentText("Подбираю музыку…").build()
      ContextCompat.startForegroundService(this, Intent(this, PlaybackService::class.java))
      ServiceCompat.startForeground(this, DefaultMediaNotificationProvider.DEFAULT_NOTIFICATION_ID, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
    } catch (_: Exception) { /* система не разрешила: играть попробуем и так */ }
  }

  /** Музыка так и не нашлась: убираем уведомление. */
  private fun <T> orQuiet(f: ListenableFuture<T>): ListenableFuture<T> {
    f.addListener({
      val error = runCatching { f.get() }.exceptionOrNull()
      if (error != null) android.util.Log.w("Syren", "не удалось начать", error)
      if (error != null && !player.isPlaying) ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
    }, mainExecutor)
    return f
  }

  /** Выполняет запрос к ядру в стороне от главного потока. */
  private fun <T> work(action: () -> T): ListenableFuture<T> {
    val f = SettableFuture.create<T>()
    Core.pool.execute { try { f.set(action()) } catch (e: Throwable) { f.setException(e) } }
    return f
  }

  private fun text(json: JSONObject, key: String) = if (json.isNull(key)) null else json.optString(key).ifEmpty { null }

  /** Песня, готовая к воспроизведению. */
  private fun playable(t: JSONObject): MediaItem {
    val extras = Bundle().apply { putString("thumb", text(t, "thumb")); putInt("duration", t.optInt("duration")) }
    val meta = MediaMetadata.Builder().setTitle(text(t, "title")).setArtist(text(t, "artist")).setExtras(extras)
      .setIsPlayable(true).setIsBrowsable(false).setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
    text(t, "thumb")?.let { meta.setArtworkUri(ArtProvider.of(it)) }
    return MediaItem.Builder().setMediaId(t.getString("id")).setUri(t.getString("url")).setMediaMetadata(meta.build()).build()
  }

  /** Та же песня в списке раздела: по её адресу потом восстанавливается весь список. */
  private fun entry(list: String, t: JSONObject) = playable(t).buildUpon().setUri(null as Uri?).setMediaId("t|$list|${t.getString("id")}").build()

  private fun folder(id: String, title: String, icon: Uri? = null, note: String? = null, grid: Boolean = false): MediaItem {
    val extras = Bundle()
    if (grid) extras.putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE, MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM)
    val meta = MediaMetadata.Builder().setTitle(title).setSubtitle(note).setArtworkUri(icon).setExtras(extras)
      .setIsBrowsable(true).setIsPlayable(false).setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED).build()
    return MediaItem.Builder().setMediaId(id).setMediaMetadata(meta).build()
  }

  private fun picture(name: String): Uri = Uri.parse("android.resource://$packageName/drawable/$name")

  private fun children(parent: String): List<MediaItem> = when {
    parent == ROOT -> listOf(
      folder("waves", "Моя волна", picture("auto_wave"), grid = true),
      folder("favs", "Избранное", picture("auto_favs")),
      folder("lists", "Плейлисты", picture("auto_lists")),
      folder("saved", "Скачанное", picture("auto_saved")),
    )
    parent == "waves" -> Core.list(this, "waves").map {
      val id = it.getString("id")
      val meta = MediaMetadata.Builder().setTitle(it.getString("title")).setArtworkUri(picture("wave_$id"))
        .setIsBrowsable(false).setIsPlayable(true).setMediaType(MediaMetadata.MEDIA_TYPE_RADIO_STATION).build()
      MediaItem.Builder().setMediaId("w|$id").setMediaMetadata(meta).build()
    }
    parent == "lists" -> Core.list(this, "lists").map {
      folder("l|" + it.getString("id"), it.getString("title"), text(it, "thumb")?.let(ArtProvider::of), "Треков: ${it.getInt("count")}")
    }
    else -> { val list = parent.removePrefix("l|"); Core.list(this, "tracks", "list" to list).map { entry(list, it) } }
  }

  /** Превращает выбор в машине в очередь: песню дополняет её списком, волну подбирает заново. */
  private fun queueFor(item: MediaItem): Pair<List<MediaItem>, Int> {
    val id = item.mediaId
    val query = item.requestMetadata.searchQuery
    val (kind, list, track) = id.split("|", limit = 3).let { Triple(it[0], it.getOrElse(1) { "" }, it.getOrElse(2) { "" }) }
    return when {
      kind == "w" -> { nextWave = list; Core.list(this, "wave", "key" to list).map(::playable) to 0 }
      kind == "t" && list.startsWith("?") -> found(list.drop(1)).let { all -> all.map(::playable) to all.indexOfFirst { it.getString("id") == track }.coerceAtLeast(0) }
      kind == "t" -> Core.list(this, "tracks", "list" to list).let { all -> all.map(::playable) to all.indexOfFirst { it.getString("id") == track }.coerceAtLeast(0) }
      // «Окей, Google, включи … в Syren»; без уточнения — волна.
      !query.isNullOrBlank() -> found(query).map(::playable) to 0
      else -> { nextWave = "mix"; Core.list(this, "wave", "key" to "mix").map(::playable) to 0 }
    }
  }

  private var nextWave: String? = null
  private val searches = object : LinkedHashMap<String, List<JSONObject>>() {
    override fun removeEldestEntry(e: MutableMap.MutableEntry<String, List<JSONObject>>?) = size > 5
  }
  private fun found(query: String): List<JSONObject> = synchronized(searches) { searches[query] }
    ?: Core.list(this, "search", "query" to query).also { synchronized(searches) { searches[query] = it } }

  private inner class Callback : MediaLibrarySession.Callback {
    /** Сам плеер. В отладочной сборке тест может подключиться отсюда же, но в роли машины. */
    private fun own(c: MediaSession.ControllerInfo) = c.packageName == packageName && !(BuildConfig.DEBUG && c.connectionHints.getBoolean("car"))

    override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult =
      if (controller.isTrusted || controller.packageName in FRIENDS || controller.packageName == packageName) super.onConnect(session, controller)
      else MediaSession.ConnectionResult.reject()

    override fun onGetLibraryRoot(
      session: MediaLibrarySession, browser: MediaSession.ControllerInfo, params: LibraryParams?
    ): ListenableFuture<LibraryResult<MediaItem>> = Futures.immediateFuture(LibraryResult.ofItem(folder(ROOT, "Syren"), params))

    override fun onGetItem(
      session: MediaLibrarySession, browser: MediaSession.ControllerInfo, mediaId: String
    ): ListenableFuture<LibraryResult<MediaItem>> = work {
      val item = listOf(ROOT, "waves").firstNotNullOfOrNull { p -> children(p).find { it.mediaId == mediaId } }
      item?.let { LibraryResult.ofItem(it, null) } ?: LibraryResult.ofError(LibraryResult.RESULT_ERROR_BAD_VALUE)
    }

    override fun onGetChildren(
      session: MediaLibrarySession, browser: MediaSession.ControllerInfo, parentId: String, page: Int, pageSize: Int, params: LibraryParams?
    ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = work {
      try {
        val part = children(parentId).drop((page.toLong() * pageSize).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()).take(minOf(pageSize, MAX_ITEMS))
        LibraryResult.ofItemList(part, params)
      } catch (e: Exception) {
        LibraryResult.ofError(LibraryResult.RESULT_ERROR_IO)
      }
    }

    override fun onSearch(
      session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, params: LibraryParams?
    ): ListenableFuture<LibraryResult<Void>> = work {
      val count = try { found(query).size } catch (_: Exception) { 0 }
      player.applicationLooper.let { android.os.Handler(it).post { session.notifySearchResultChanged(browser, query, count, params) } }
      LibraryResult.ofVoid(params)
    }

    override fun onGetSearchResult(
      session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, page: Int, pageSize: Int, params: LibraryParams?
    ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> = work {
      LibraryResult.ofItemList(found(query).drop(page * minOf(pageSize, MAX_ITEMS)).take(minOf(pageSize, MAX_ITEMS)).map { entry("?$query", it) }, params)
    }

    override fun onSetMediaItems(
      session: MediaSession, controller: MediaSession.ControllerInfo, items: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long
    ): ListenableFuture<MediaItemsWithStartPosition> {
      if (own(controller)) {
        foreign = false
        wave = null
        return Futures.immediateFuture(MediaItemsWithStartPosition(items.map(::withAddress), startIndex, startPositionMs))
      }
      val wanted = items.firstOrNull() ?: return Futures.immediateFailedFuture(IllegalArgumentException())
      announce()
      return orQuiet(work {
        nextWave = null
        val (queue, index) = queueFor(wanted)
        if (queue.isEmpty()) throw IllegalStateException("Здесь пока пусто")
        wave = nextWave
        foreign = true
        MediaItemsWithStartPosition(queue, index, C.TIME_UNSET)
      })
    }

    override fun onAddMediaItems(
      session: MediaSession, controller: MediaSession.ControllerInfo, items: MutableList<MediaItem>
    ): ListenableFuture<MutableList<MediaItem>> {
      if (own(controller)) return Futures.immediateFuture(items.map(::withAddress).toMutableList())
      // Адреса от посторонних не принимаем: только то, что нашли сами.
      return work { items.flatMap { queueFor(it).first.take(1) }.toMutableList() }
    }

    /** Кнопка «играть» на руле или наушниках, когда плеер закрыт: продолжаем прежнюю очередь. */
    override fun onPlaybackResumption(session: MediaSession, controller: MediaSession.ControllerInfo): ListenableFuture<MediaItemsWithStartPosition> = work {
      android.os.Handler(player.applicationLooper).post { announce() }
      val saved = Core.one(this@PlaybackService, "resume")
      val all = saved.getJSONArray("items").let { a -> List(a.length()) { playable(a.getJSONObject(it)) } }
      foreign = true
      if (all.isNotEmpty()) MediaItemsWithStartPosition(all, saved.getInt("index").coerceIn(all.indices), C.TIME_UNSET)
      else {
        wave = "mix"
        MediaItemsWithStartPosition(Core.list(this@PlaybackService, "wave", "key" to "mix").map(::playable), 0, C.TIME_UNSET)
      }
    }

    private fun withAddress(item: MediaItem) = item.buildUpon().setUri(item.requestMetadata.mediaUri).build()
  }

  /** Продолжает волну, начатую из машины, и записывает прослушанное, пока экран плеера закрыт. */
  private inner class Journal : Player.Listener {
    private var loading = false
    private val lengths = HashMap<String, Long>()

    override fun onPlaybackStateChanged(state: Int) {
      val id = player.currentMediaItem?.mediaId ?: return
      if (player.duration != C.TIME_UNSET) lengths[id] = player.duration
    }

    override fun onMediaItemTransition(item: MediaItem?, reason: Int) = topUp()

    override fun onPositionDiscontinuity(old: Player.PositionInfo, new: Player.PositionInfo, reason: Int) {
      val item = old.mediaItem ?: return
      if (old.mediaItemIndex == new.mediaItemIndex || SystemClock.elapsedRealtime() - NativePlugin.lastPoll < 5_000) return
      val length = lengths[item.mediaId] ?: return
      val part = old.positionMs.toDouble() / length
      val kind = when {
        reason == Player.DISCONTINUITY_REASON_AUTO_TRANSITION || part >= 0.6 -> "finish"
        part < 0.3 && new.mediaItemIndex == old.mediaItemIndex + 1 -> "skip"
        else -> return
      }
      val track = describe(item)
      Core.pool.execute { try { Core.tell(this@PlaybackService, "heard", "track" to track, "kind" to kind, "at" to System.currentTimeMillis()) } catch (_: Exception) {} }
    }

    /** Продолжает волну. Не вышло — пробует ещё, потому что впереди может быть всего пара песен. */
    private fun topUp(tries: Int = 3) {
      val key = wave ?: return
      if (loading || player.mediaItemCount - player.currentMediaItemIndex > 5) return
      loading = true
      val queue = JSONArray((0 until player.mediaItemCount).map { describe(player.getMediaItemAt(it)) })
      Futures.addCallback(work { Core.list(this@PlaybackService, "wave", "key" to key, "queue" to queue).map(::playable) },
        object : com.google.common.util.concurrent.FutureCallback<List<MediaItem>> {
          override fun onSuccess(more: List<MediaItem>) {
            loading = false
            if (wave == key) player.addMediaItems(more)
          }
          override fun onFailure(t: Throwable) {
            loading = false
            android.util.Log.w("Syren", "волна не продолжилась", t)
            if (tries > 1) android.os.Handler(mainLooper).postDelayed({ if (wave == key) topUp(tries - 1) }, 5_000)
          }
        }, mainExecutor)
    }
  }

  companion object {
    private const val ROOT = "root"
    private const val CHANNEL = "playback"
    /** Машина не показывает длинные списки, а большой ответ не проходит между процессами. */
    private const val MAX_ITEMS = 200

    /** Кому, кроме системы, разрешено управлять плеером и видеть медиатеку. */
    private val FRIENDS = setOf(
      "com.google.android.projection.gearhead", "com.google.android.googlequicksearchbox", "com.google.android.carassistant",
      "com.google.android.wearable.app", "com.android.systemui", "com.android.bluetooth", "com.google.android.bluetooth",
    )

    /** Очередь задала не сама программа, а машина или кнопка: экран плеера ещё о ней не знает. */
    @Volatile var foreign = false
    /** Волна, которую продолжает сервис; null — очередь ведёт экран плеера. */
    @Volatile var wave: String? = null

    fun describe(item: MediaItem): JSONObject {
      val m = item.mediaMetadata
      return JSONObject().put("id", item.mediaId).put("title", m.title?.toString() ?: "").put("artist", m.artist?.toString() ?: "")
        .put("thumb", m.extras?.getString("thumb") ?: JSONObject.NULL)
        .put("duration", m.extras?.getInt("duration")?.takeIf { it > 0 } ?: JSONObject.NULL)
    }
  }
}
