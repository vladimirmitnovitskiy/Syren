package io.syren.music

import android.content.ContentProvider
import android.content.ContentValues
import android.net.Uri
import android.os.ParcelFileDescriptor
import java.io.File
import java.io.FileNotFoundException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

/** Обложки для машины: Android Auto показывает картинки только от самого приложения, не из интернета. */
class ArtProvider : ContentProvider() {
  override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
    val address = uri.getQueryParameter("u") ?: throw FileNotFoundException()
    val url = URL(address)
    if (mode != "r" || url.protocol != "https" || HOSTS.none { url.host == it || url.host.endsWith(".$it") }) throw FileNotFoundException()
    val dir = File(context!!.cacheDir, "art").apply { mkdirs() }
    val name = MessageDigest.getInstance("SHA-256").digest(address.toByteArray()).joinToString("") { "%02x".format(it) }
    val file = File(dir, name)
    if (!file.exists()) {
      dir.listFiles()?.takeIf { it.size > 400 }?.sortedBy { it.lastModified() }?.take(200)?.forEach { it.delete() }
      val part = File.createTempFile("art", null, dir)
      try {
        val c = url.openConnection() as HttpURLConnection
        c.connectTimeout = 8_000
        c.readTimeout = 8_000
        c.inputStream.use { from -> part.outputStream().use { from.copyTo(it) } }
        part.renameTo(file)
      } catch (e: Exception) {
        part.delete()
        throw FileNotFoundException(e.message)
      }
    }
    return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
  }

  override fun onCreate() = true
  override fun getType(uri: Uri) = "image/jpeg"
  override fun query(u: Uri, p: Array<String>?, s: String?, a: Array<String>?, o: String?) = null
  override fun insert(u: Uri, v: ContentValues?) = null
  override fun update(u: Uri, v: ContentValues?, s: String?, a: Array<String>?) = 0
  override fun delete(u: Uri, s: String?, a: Array<String>?) = 0

  companion object {
    private val HOSTS = listOf("ytimg.com", "googleusercontent.com", "ggpht.com")
    fun of(address: String): Uri = Uri.Builder().scheme("content").authority("io.syren.music.art").appendQueryParameter("u", address).build()
  }
}
