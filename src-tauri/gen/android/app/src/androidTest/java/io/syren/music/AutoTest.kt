package io.syren.music

import android.content.ComponentName
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaBrowser
import androidx.media3.session.SessionToken
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.concurrent.Callable
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** Ведёт себя как машина: подключается к плееру, у которого не открыт экран. */
@OptIn(UnstableApi::class)
@RunWith(AndroidJUnit4::class)
class AutoTest {
  private val inst = InstrumentationRegistry.getInstrumentation()
  private val app = inst.targetContext
  private lateinit var browser: MediaBrowser

  private fun <T> main(action: () -> T): T {
    val t = FutureTask(Callable { action() })
    inst.runOnMainSync(t)
    return t.get()
  }

  private fun track(id: String, title: String) = JSONObject().put("id", id).put("title", title).put("artist", "Кино").put("duration", 20)

  private fun wait(what: String, seconds: Int = 20, ready: () -> Boolean) {
    repeat(seconds * 10) { if (main(ready)) return; Thread.sleep(100) }
    val state = main { "state=${browser.playbackState} count=${browser.mediaItemCount} index=${browser.currentMediaItemIndex} error=${browser.playerError?.cause}" }
    throw AssertionError("$what: $state")
  }

  private fun children(id: String): List<MediaItem> =
    main { browser.getChildren(id, 0, 100, null) }.get(40, TimeUnit.SECONDS).let { r -> r.value ?: throw AssertionError("$id: код ${r.resultCode}") }

  @Before fun prepare() {
    val dir = app.dataDir
    val files = File(dir, "downloads").apply { mkdirs() }
    val saved = JSONObject()
    val songs = listOf(track("aaaaaaaaaa1", "Первая"), track("aaaaaaaaaa2", "Вторая"), track("aaaaaaaaaa3", "Третья"))
    songs.forEachIndexed { i, t ->
      val f = File(files, "$i.m4a")
      inst.context.assets.open("tone.m4a").use { from -> f.outputStream().use { from.copyTo(it) } }
      saved.put(t.getString("id"), JSONObject().put("track", t).put("file", f.absolutePath).put("at", 10 - i))
    }
    File(dir, "downloads.json").writeText(saved.toString())
    File(dir, "library.json").writeText(JSONObject()
      .put("favs", JSONArray(listOf(track("4D7u5KF7SP8", "Get Lucky").put("artist", "Daft Punk")) + songs))
      .put("lists", JSONArray().put(JSONObject().put("id", "7").put("name", "В дорогу").put("tracks", JSONArray(songs))))
      .put("queue", JSONArray(songs)).put("index", 1).put("uncensored", false).toString())
    val token = SessionToken(app, ComponentName(app, PlaybackService::class.java))
    browser = main { MediaBrowser.Builder(app, token).setConnectionHints(android.os.Bundle().apply { putBoolean("car", true) }).buildAsync() }.get(30, TimeUnit.SECONDS)
  }

  @After fun close() { if (::browser.isInitialized) main { browser.stop(); browser.clearMediaItems(); browser.release() } }

  @Test fun showsSections() {
    val root = main { browser.getLibraryRoot(null) }.get(10, TimeUnit.SECONDS).value!!
    assertEquals(listOf("Моя волна", "Избранное", "Плейлисты", "Скачанное"), children(root.mediaId).map { it.mediaMetadata.title.toString() })
    val waves = children("waves")
    assertEquals(13, waves.size)
    assertTrue(waves.all { it.mediaMetadata.isPlayable == true })
    waves.forEach { app.contentResolver.openInputStream(it.mediaMetadata.artworkUri!!)!!.use { s -> assertTrue(s.read() >= 0) } }
    assertEquals(4, children("favs").size)
    val list = children("lists").single()
    assertEquals("В дорогу", list.mediaMetadata.title.toString())
    assertEquals(listOf("Первая", "Вторая", "Третья"), children(list.mediaId).map { it.mediaMetadata.title.toString() })
  }

  @Test fun playsListFromChosenSong() {
    val second = children("saved")[1]
    main { browser.setMediaItem(second); browser.prepare(); browser.play() }
    wait("музыка не пошла") { browser.isPlaying && browser.currentPosition > 500 }
    main {
      assertEquals(3, browser.mediaItemCount)
      assertEquals("aaaaaaaaaa2", browser.currentMediaItem!!.mediaId)
    }
    assertTrue(PlaybackService.foreign)
    assertNull(PlaybackService.wave)
    // Дослушанное без открытого экрана записывается для волны.
    main { browser.seekTo(18_000) }
    wait("следующая песня не включилась") { browser.currentMediaItem?.mediaId == "aaaaaaaaaa3" }
    repeat(50) { if (File(app.dataDir, "heard.json").exists()) return@repeat; Thread.sleep(100) }
    val heard = JSONArray(File(app.dataDir, "heard.json").readText())
    assertEquals("finish", heard.getJSONObject(heard.length() - 1).getString("kind"))
  }

  @Test fun openedPlayerPicksUpTheQueue() {
    val first = children("l|7")[0]
    main { browser.setMediaItem(first); browser.prepare(); browser.play() }
    wait("музыка не пошла") { browser.isPlaying && browser.currentPosition > 300 }
    app.startActivity(android.content.Intent(app, MainActivity::class.java).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
    // Экран плеера забирает очередь себе, а песня в это время не прерывается.
    wait("плеер не подхватил очередь", 40) { !PlaybackService.foreign }
    val at = main { browser.currentPosition }
    Thread.sleep(1500)
    main {
      assertEquals(3, browser.mediaItemCount)
      assertTrue("песня прервалась: $at -> ${browser.currentPosition}", browser.isPlaying && (browser.currentPosition > at + 800 || browser.currentMediaItemIndex > 0))
    }
    assertTrue("экран должен сам следить за прослушанным", android.os.SystemClock.elapsedRealtime() - NativePlugin.lastPoll < 3000)
  }

  private fun activities(): Collection<android.app.Activity> = main {
    androidx.test.runner.lifecycle.Stage.values().filter { it != androidx.test.runner.lifecycle.Stage.DESTROYED }
      .flatMap { androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(it) }
  }

  /** Система закрыла окно: музыка играет дальше, а открытый снова плеер работает. */
  @Test fun survivesClosedWindow() {
    fun open() {
      val since = android.os.SystemClock.elapsedRealtime()
      app.startActivity(android.content.Intent(app, MainActivity::class.java).addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
      repeat(300) { if (NativePlugin.lastPoll > since) return; Thread.sleep(100) }
      throw AssertionError("экран плеера не ожил")
    }
    main { browser.setMediaItem(MediaItem.Builder().setMediaId("t|saved|aaaaaaaaaa1").build()); browser.prepare(); browser.play() }
    wait("музыка не пошла") { browser.isPlaying }
    open()
    activities().forEach { a -> main { a.finish() } }
    Thread.sleep(2500)
    assertTrue("окно не закрылось", activities().isEmpty())
    main { assertTrue("музыка остановилась вместе с окном", browser.isPlaying) }
    open()
    main { assertTrue("музыка прервалась при открытии", browser.isPlaying) }
  }

  @Test fun startsWaveAndKeepsItGoing() {
    main { browser.setMediaItem(MediaItem.Builder().setMediaId("w|calm").build()); browser.prepare() }
    wait("волна не подобралась", 60) { browser.mediaItemCount >= 5 }
    assertEquals("calm", PlaybackService.wave)
    val before = main { browser.mediaItemCount }
    main { browser.seekTo(before - 2, 0) }
    wait("волна не продолжилась", 60) { browser.mediaItemCount > before }
    main { assertEquals("повторы", browser.mediaItemCount, (0 until browser.mediaItemCount).map { browser.getMediaItemAt(it).mediaId }.toSet().size) }
  }

  @Test fun findsByVoice() {
    val request = MediaItem.RequestMetadata.Builder().setSearchQuery("кино группа крови").build()
    main { browser.setMediaItem(MediaItem.Builder().setRequestMetadata(request).build()); browser.prepare() }
    wait("поиск голосом не сработал", 60) { browser.mediaItemCount >= 5 }
    main { assertTrue(browser.getMediaItemAt(0).mediaMetadata.title.toString(), browser.getMediaItemAt(0).mediaMetadata.title.toString().contains("Группа крови", true)) }
  }

  @Test fun showsCovers() {
    val address = "https://i.ytimg.com/vi/5NV6Rdv1a3I/hqdefault.jpg"
    assertTrue(app.contentResolver.openInputStream(ArtProvider.of(address))!!.use { it.readBytes().size } > 3000)
    // Посторонние адреса через нас не открыть.
    val refused = runCatching { app.contentResolver.openInputStream(ArtProvider.of("https://example.com/a.jpg")) }.isFailure
    assertTrue(refused)
  }

  @Test fun rejectsStrangers() {
    // Адрес из чужого запроса не используется: плеер играет только то, что нашёл сам.
    val evil = MediaItem.Builder().setMediaId("t|saved|aaaaaaaaaa1")
      .setRequestMetadata(MediaItem.RequestMetadata.Builder().setMediaUri(android.net.Uri.parse("http://10.0.0.1/x")).build()).build()
    main { browser.setMediaItem(evil); browser.prepare(); browser.play() }
    wait("музыка не пошла") { browser.isPlaying && browser.playbackState == Player.STATE_READY }
  }
}
