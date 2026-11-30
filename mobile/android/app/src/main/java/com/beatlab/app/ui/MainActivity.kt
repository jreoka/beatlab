package com.beatlab.app.ui

import android.Manifest
import android.os.Build
import android.os.Bundle
import android.webkit.WebStorage
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.LibraryMusic
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import com.beatlab.app.data.Api
import com.beatlab.app.data.Collection
import kotlinx.coroutines.launch

val Accent = Color(0xFF1ED760)

private val BeatlabColors = darkColorScheme(
    primary = Accent,
    onPrimary = Color.Black,
    background = Color(0xFF0B0B0D),
    surface = Color(0xFF0B0B0D),
    surfaceVariant = Color(0xFF1A1A1F),
    surfaceContainer = Color(0xFF141418),
    onBackground = Color.White,
    onSurface = Color.White,
)

class MainActivity : ComponentActivity() {
    private lateinit var player: PlayerConnection

    private val webSignIn = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {}
    private val notifPermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        player = PlayerConnection(this)
        if (Build.VERSION.SDK_INT >= 33) notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)

        setContent {
            MaterialTheme(colorScheme = BeatlabColors) {
                val token by Api.token.collectAsState()
                if (token.isNullOrEmpty()) {
                    SignInScreen(onWebSignIn = {
                        webSignIn.launch(android.content.Intent(this, WebSignInActivity::class.java))
                    })
                } else {
                    MainScreen(player, onSignOut = {
                        player.stop()
                        WebStorage.getInstance().deleteAllData()
                    })
                }
            }
        }
    }

    override fun onDestroy() {
        player.release()
        super.onDestroy()
    }
}

private enum class Tab(val label: String) { HOME("Home"), SEARCH("Search"), LIBRARY("Library") }

@Composable
private fun MainScreen(player: PlayerConnection, onSignOut: () -> Unit) {
    var tab by rememberSaveable { mutableStateOf(Tab.HOME) }
    // A simple back stack of opened playlists/albums/artists.
    var stack by remember { mutableStateOf(listOf<Collection>()) }
    var nowPlayingOpen by rememberSaveable { mutableStateOf(false) }
    val np by player.state.collectAsState()
    val scope = rememberCoroutineScope()

    BackHandler(enabled = nowPlayingOpen || stack.isNotEmpty()) {
        if (nowPlayingOpen) nowPlayingOpen = false else stack = stack.dropLast(1)
    }
    val open: (Collection) -> Unit = { stack = stack + it }

    if (nowPlayingOpen && np.mediaId.isNotEmpty()) {
        NowPlayingScreen(np, player, onClose = { nowPlayingOpen = false })
        return
    }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        bottomBar = {
            Column {
                if (np.mediaId.isNotEmpty()) MiniPlayer(np, player, onOpen = { nowPlayingOpen = true })
                NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainer) {
                    Tab.entries.forEach { t ->
                        NavigationBarItem(
                            selected = tab == t,
                            onClick = { tab = t; stack = emptyList() },
                            icon = {
                                Icon(when (t) {
                                    Tab.HOME -> Icons.Filled.Home
                                    Tab.SEARCH -> Icons.Filled.Search
                                    Tab.LIBRARY -> Icons.Filled.LibraryMusic
                                }, contentDescription = t.label)
                            },
                            label = { Text(t.label) },
                        )
                    }
                }
            }
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding)) {
            val top = stack.lastOrNull()
            when {
                top != null -> CollectionScreen(top, player, onOpen = open, onBack = { stack = stack.dropLast(1) })
                tab == Tab.HOME -> HomeScreen(player, onOpen = open)
                tab == Tab.SEARCH -> SearchScreen(player, onOpen = open)
                tab == Tab.LIBRARY -> LibraryScreen(player, onOpen = open, onSignOut = {
                    onSignOut()
                    scope.launch { Api.signOut() }
                })
            }
        }
    }
}
