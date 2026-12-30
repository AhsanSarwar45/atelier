package app.atelier.android

import android.app.Activity
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.window.OnBackInvokedDispatcher
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread

/** The saved servers and the field for a new one: the first screen, Switch server, and what shows when a server can't be reached. */
class ServersActivity : Activity() {
    private lateinit var servers: SavedServers
    private lateinit var address: EditText
    private val main = Handler(Looper.getMainLooper())
    /** The server that could not be reached, if that is why the screen opened. */
    private var unreachable: String? = null
    private var inFront = false

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        servers = SavedServers.of(this)
        setContentView(R.layout.servers)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        ViewCompat.setOnApplyWindowInsetsListener(findViewById(R.id.screen)) { view, insets ->
            val taken = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime())
            view.setPadding(taken.left, taken.top, taken.right, taken.bottom)
            WindowInsetsCompat.CONSUMED
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, ::goBack)
        }
        address = findViewById(R.id.address)
        address.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_GO) connectTyped()
            action == EditorInfo.IME_ACTION_GO
        }
        findViewById<Button>(R.id.connect).setOnClickListener { connectTyped() }
        read(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        read(intent)
    }

    override fun onResume() {
        super.onResume()
        inFront = true
        unreachable?.let(::retry)
    }

    override fun onPause() {
        inFront = false
        main.removeCallbacksAndMessages(null)
        super.onPause()
    }

    private fun read(intent: Intent) {
        // Any web page can open such a link, so the user still has to connect.
        intent.data?.getQueryParameter("url")?.let(ServerAddress::from)?.let { address.setText(ServerAddress.name(it)) }
        unreachable = intent.getStringExtra(UNREACHABLE)
        draw()
    }

    private fun draw() {
        findViewById<TextView>(R.id.title).setText(if (servers.all.isEmpty()) R.string.connect_title else R.string.switch_server)
        findViewById<TextView>(R.id.problem).apply {
            visibility = if (unreachable == null) View.GONE else View.VISIBLE
            text = unreachable?.let { getString(R.string.unreachable, ServerAddress.name(it)) }
        }
        val list = findViewById<LinearLayout>(R.id.servers)
        list.removeAllViews()
        for (server in servers.all) {
            val row = layoutInflater.inflate(R.layout.server, list, false)
            val name = ServerAddress.name(server)
            row.findViewById<TextView>(R.id.name).text = name
            row.findViewById<View>(R.id.current).visibility = if (server == servers.current) View.VISIBLE else View.GONE
            row.setOnClickListener { connect(server) }
            row.findViewById<View>(R.id.remove).apply {
                contentDescription = getString(R.string.remove_server, name)
                setOnClickListener { remove(server) }
            }
            list.addView(row)
        }
    }

    private fun connectTyped() {
        val server = ServerAddress.from(address.text.toString())
        if (server != null) connect(server) else address.error = getString(R.string.address_invalid)
    }

    private fun connect(server: String) {
        servers.connect(server)
        startActivity(Intent(this, MainActivity::class.java))
        finish()
    }

    private fun remove(server: String) {
        servers.remove(server)
        if (servers.current == null) {
            NotificationService.stop(this)
            SiftActivity.enable(this, false)
        }
        if (server == unreachable) unreachable = null
        draw()
    }

    /** Opens the server by itself as soon as it answers. */
    private fun retry(server: String) {
        thread(isDaemon = true) {
            val answers = try {
                (URL("$server/").openConnection() as HttpURLConnection).run {
                    requestMethod = "HEAD"
                    connectTimeout = RETRY_MS.toInt()
                    readTimeout = RETRY_MS.toInt()
                    responseCode.also { disconnect() }
                }
                true
            } catch (_: IOException) {
                false
            }
            main.post {
                if (!inFront || unreachable != server) return@post
                // Not while the user is typing another address.
                if (answers && address.text.isEmpty()) connect(server) else main.postDelayed({ if (inFront && unreachable == server) retry(server) }, RETRY_MS)
            }
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() = goBack()

    /** Behind this screen is the server's page, unless there is nothing to show there. */
    private fun goBack() {
        if (servers.current == null || unreachable != null) finishAffinity() else finish()
    }

    companion object {
        const val UNREACHABLE = "unreachable"
        private const val RETRY_MS = 3_000L
    }
}
