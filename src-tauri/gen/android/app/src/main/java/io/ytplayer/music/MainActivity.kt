package io.ytplayer.music

import android.os.Bundle
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  private var web: WebView? = null

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    web = webView
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // «Назад» возвращает на шаг внутри плеера, а с главных вкладок сворачивает его:
    // закрытие окна остановило бы музыку.
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        val w = web ?: return moveTaskToBack(true).let {}
        w.evaluateJavascript("goBack()") { if (it != "true") moveTaskToBack(true) }
      }
    })
  }
}
