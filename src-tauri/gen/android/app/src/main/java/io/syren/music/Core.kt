package io.syren.music

import android.content.Context
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import org.json.JSONArray
import org.json.JSONObject

/** Ядро на Rust: поток, медиатека и волна. Работает и тогда, когда экран плеера не открыт. */
object Core {
  init { System.loadLibrary("syren_lib") }

  /** Запросы ждут сеть, поэтому выполняются только здесь. */
  val pool: ExecutorService = Executors.newFixedThreadPool(3)

  @JvmStatic private external fun call(request: String): String

  private fun ask(context: Context, op: String, args: Map<String, Any?>): Any {
    val q = JSONObject(args).put("op", op)
      .put("data", context.dataDir.absolutePath).put("cache", context.cacheDir.absolutePath)
    val a = JSONObject(call(q.toString()))
    if (a.has("error")) throw IllegalStateException(a.getString("error"))
    return a.get("ok")
  }

  fun list(context: Context, op: String, vararg args: Pair<String, Any?>): List<JSONObject> =
    (ask(context, op, args.toMap()) as JSONArray).let { a -> List(a.length()) { a.getJSONObject(it) } }

  fun one(context: Context, op: String, vararg args: Pair<String, Any?>): JSONObject = ask(context, op, args.toMap()) as JSONObject

  fun tell(context: Context, op: String, vararg args: Pair<String, Any?>) { ask(context, op, args.toMap()) }
}
