package io.ytplayer.music

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.webkit.CookieManager
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.ComponentActivity
import androidx.activity.addCallback
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

/** Страница входа Google. Закрывается сама, когда вход выполнен. */
class LoginActivity : ComponentActivity() {
  @SuppressLint("SetJavaScriptEnabled")
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    val web = WebView(this)
    setContentView(web)
    ViewCompat.setOnApplyWindowInsetsListener(web) { v, insets ->
      val b = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime())
      v.setPadding(b.left, b.top, b.right, b.bottom)
      insets
    }
    CookieManager.getInstance().setAcceptThirdPartyCookies(web, true)
    web.settings.javaScriptEnabled = true
    web.settings.domStorageEnabled = true
    web.webViewClient = object : WebViewClient() {
      override fun onPageFinished(view: WebView, url: String) {
        val cookies = CookieManager.getInstance().getCookie("https://www.youtube.com") ?: return
        if (!cookies.contains("LOGIN_INFO=") || !cookies.contains("SAPISID=")) return
        CookieManager.getInstance().flush()
        setResult(Activity.RESULT_OK, Intent().putExtra("cookies", cookies))
        finish()
      }
    }
    onBackPressedDispatcher.addCallback(this) { if (web.canGoBack()) web.goBack() else finish() }
    web.loadUrl(
      "https://accounts.google.com/ServiceLogin?service=youtube&continue=" +
        "https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3D%252F"
    )
  }
}
