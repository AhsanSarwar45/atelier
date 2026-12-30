package app.atelier.android

import android.annotation.SuppressLint
import android.app.Activity
import android.net.Uri
import android.os.Message
import android.view.View
import android.webkit.RenderProcessGoneDetail
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONException
import org.json.JSONObject

/**
 * One server's page in a web view, and the messages between it and the app.
 *
 * The page finds the app as `window.AtelierApp` (`src/workbench/android-app.ts`).
 * Android adds that object only to pages of this server.
 */
@SuppressLint("SetJavaScriptEnabled", "ViewConstructor")
class ServerPage(activity: Activity, val server: String, private val owner: Owner) {
    interface Owner {
        /** A page begins to load, in place of the one before. */
        fun loading()
        fun visited(url: String)
        fun loaded()
        fun unreachable()
        /** Android ended the web view's process. */
        fun gone()
        /** Opens a link outside the app. */
        fun leave(url: String)
        fun download(url: String, name: String)
        /** Updates the app with the APK at `url`. */
        fun update(url: String)
        fun said(message: JSONObject)
        fun chooseFiles(files: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams)
        fun fill(view: View, done: WebChromeClient.CustomViewCallback)
        fun unfill()
    }

    val view = PageView(activity) { tell(JSONObject().put("type", "selection").put("action", it.key)) }
    /** The address that could not be loaded. */
    var failed: String? = null
        private set
    /** The way back to the page, once it has sent its first message. */
    private var page: JavaScriptReplyProxy? = null

    init {
        view.setBackgroundColor(activity.getColor(R.color.surface))
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            useWideViewPort = true
            mediaPlaybackRequiresUserGesture = false
            setSupportMultipleWindows(true)
        }
        view.webViewClient = Client()
        view.webChromeClient = Chrome()
        view.setDownloadListener { url, _, disposition, type, _ ->
            if (URLUtil.isNetworkUrl(url)) follow(url) { owner.download(url, URLUtil.guessFileName(url, disposition, type)) }
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(view, "AtelierApp", setOf(server)) { _, message, _, isMainFrame, reply ->
                if (isMainFrame) {
                    page = reply
                    try {
                        owner.said(JSONObject(message.data.orEmpty()))
                    } catch (_: JSONException) {
                        // A page of another version; it goes without an answer.
                    }
                }
            }
        }
    }

    fun load(url: String) {
        failed = null
        page = null
        view.loadUrl(url)
    }

    /** Opens a page of the server, without loading the app again when it is already there. */
    fun open(url: String) {
        if (url == view.url && failed == null) return
        if (page == null || failed != null) return load(url)
        tell(JSONObject().put("type", "open").put("href", url.removePrefix(server)))
    }

    /** Shows a side of the app, at `url` unless the page is on that side already. */
    fun turn(side: Side, url: String) {
        if (page == null || failed != null) return open(url)
        tell(JSONObject().put("type", "side").put("side", side.key).put("href", url.removePrefix(server)))
    }

    fun tell(message: JSONObject) {
        page?.postMessage(message.toString())
    }

    fun close() = view.destroy()

    /** Sends a link to where it belongs, or does `inside` when that is here. */
    private fun follow(url: String, inside: () -> Unit) {
        when {
            !ServerAddress.owns(server, url) -> owner.leave(url)
            Uri.parse(url).path == AppUpdate.PATH -> owner.update(url)
            else -> inside()
        }
    }

    private inner class Client : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            if (!request.isForMainFrame) return false
            var stays = false
            follow(request.url.toString()) { stays = true }
            return !stays
        }

        override fun onPageStarted(view: WebView, url: String, icon: android.graphics.Bitmap?) {
            page = null
            this@ServerPage.view.actions = emptyList()
            owner.loading()
        }

        override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
            if (failed == null) owner.visited(url)
        }

        override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
            if (!request.isForMainFrame) return
            failed = request.url.toString()
            view.visibility = View.INVISIBLE
            owner.unreachable()
        }

        override fun onPageCommitVisible(view: WebView, url: String) {
            if (failed == null) view.visibility = View.VISIBLE
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (failed == null) owner.loaded()
        }

        override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
            owner.gone()
            return true
        }
    }

    private inner class Chrome : WebChromeClient() {
        override fun onShowFileChooser(view: WebView, files: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
            owner.chooseFiles(files, params)
            return true
        }

        override fun onShowCustomView(view: View, done: CustomViewCallback) = owner.fill(view, done)
        override fun onHideCustomView() = owner.unfill()

        /** A link to a new window: Android tells its address only to a web view made for it. */
        override fun onCreateWindow(view: WebView, isDialog: Boolean, isUserGesture: Boolean, result: Message): Boolean {
            val window = WebView(view.context)
            window.webViewClient = object : WebViewClient() {
                private var followed = false

                private fun take(url: String) {
                    if (followed || url == "about:blank") return
                    followed = true
                    // A file of the server fills the browser's window, not the app's.
                    if (Uri.parse(url).path.orEmpty().startsWith("/api/")) owner.leave(url) else follow(url) { load(url) }
                    window.stopLoading()
                    window.post(window::destroy)
                }

                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    take(request.url.toString())
                    return true
                }

                override fun onPageStarted(view: WebView, url: String, icon: android.graphics.Bitmap?) = take(url)
            }
            (result.obj as WebView.WebViewTransport).webView = window
            result.sendToTarget()
            return true
        }
    }
}
