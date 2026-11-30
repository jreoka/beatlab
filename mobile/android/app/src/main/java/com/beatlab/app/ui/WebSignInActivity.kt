package com.beatlab.app.ui

import android.annotation.SuppressLint
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.ComponentActivity
import com.beatlab.app.data.Api

/**
 * Fallback sign-in through the web player for flows the native form can't
 * handle (security check, two-factor codes, account restore). Once the web
 * page stores its session token, we copy it and close.
 */
class WebSignInActivity : ComponentActivity() {
    private val handler = Handler(Looper.getMainLooper())
    private lateinit var web: WebView

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        web = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.mediaPlaybackRequiresUserGesture = true
            webViewClient = WebViewClient()
        }
        setContentView(web)
        // Start signed out so we pick up a fresh token from this sign-in.
        web.loadUrl(Api.SERVER + "/")
        handler.post(poll)
    }

    private val poll = object : Runnable {
        override fun run() {
            web.evaluateJavascript("(function(){try{return localStorage.getItem('beatlab_token')||''}catch(e){return ''}})()") { raw ->
                val token = raw?.trim('"').orEmpty()
                if (token.isNotEmpty() && token != "null") {
                    Api.saveToken(token)
                    setResult(RESULT_OK)
                    finish()
                } else {
                    handler.postDelayed(this, 800)
                }
            }
        }
    }

    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        web.destroy()
        super.onDestroy()
    }
}
