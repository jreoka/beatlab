package com.beatlab.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.FavoriteBorder
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.SkipPrevious
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import com.beatlab.app.data.Api
import com.beatlab.app.data.Collection
import com.beatlab.app.data.CollectionKind
import com.beatlab.app.data.Home
import com.beatlab.app.data.Library
import com.beatlab.app.data.SearchResults
import com.beatlab.app.data.SignInResult
import com.beatlab.app.data.Track
import com.beatlab.app.data.TrackList
import com.beatlab.app.playback.Catalog
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private val Muted = Color(0xFFA7A7AD)

// ---- Sign in ----------------------------------------------------------------

@Composable
fun SignInScreen(onWebSignIn: () -> Unit) {
    var username by rememberSaveable { mutableStateOf("") }
    var password by rememberSaveable { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var needsWeb by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    fun submit() {
        if (busy || username.isBlank() || password.isEmpty()) return
        busy = true; error = null
        scope.launch {
            when (val r = Api.signIn(username.trim(), password)) {
                is SignInResult.Success -> Unit
                is SignInResult.NeedsWeb -> needsWeb = r.reason
                is SignInResult.Error -> error = r.message
            }
            busy = false
        }
    }

    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).statusBarsPadding().padding(28.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        Text("Beatlab", fontSize = 40.sp, fontWeight = FontWeight.Black, color = Accent)
        Text("Sign in to start listening", color = Muted)
        Spacer(Modifier.height(28.dp))
        OutlinedTextField(username, { username = it }, label = { Text("Username") }, singleLine = true,
            modifier = Modifier.fillMaxWidth(),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next))
        Spacer(Modifier.height(12.dp))
        OutlinedTextField(password, { password = it }, label = { Text("Password") }, singleLine = true,
            modifier = Modifier.fillMaxWidth(),
            visualTransformation = PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { submit() }))
        error?.let { Text(it, color = Color(0xFFFF6B6B), modifier = Modifier.padding(top = 12.dp)) }
        needsWeb?.let {
            Text("$it Continue on the Beatlab sign-in page.", color = Muted, modifier = Modifier.padding(top = 12.dp))
        }
        Spacer(Modifier.height(20.dp))
        Button(onClick = { if (needsWeb != null) onWebSignIn() else submit() },
            enabled = !busy, modifier = Modifier.fillMaxWidth().height(50.dp)) {
            if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp, color = Color.Black)
            else Text(if (needsWeb != null) "Continue" else "Sign in", fontWeight = FontWeight.Bold)
        }
        TextButton(onClick = onWebSignIn, modifier = Modifier.fillMaxWidth()) {
            Text("Create an account or sign in on the web", color = Muted)
        }
    }
}

// ---- Shared pieces -------------------------------------------------------------

@Composable
private fun <T> Loader(key: Any?, load: suspend () -> T, content: @Composable (T) -> Unit) {
    var data by remember(key) { mutableStateOf<T?>(null) }
    var error by remember(key) { mutableStateOf<String?>(null) }
    var attempt by remember(key) { mutableStateOf(0) }
    LaunchedEffect(key, attempt) {
        error = null
        runCatching { load() }.onSuccess { data = it }.onFailure { error = it.message ?: "Something went wrong" }
    }
    val d = data
    when {
        d != null -> content(d)
        error != null -> Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
            Text(error!!, color = Muted)
            TextButton(onClick = { attempt++ }) { Text("Retry") }
        }
        else -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
    }
}

@Composable
private fun SectionTitle(text: String) {
    Text(text, fontSize = 20.sp, fontWeight = FontWeight.Bold,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 22.dp, bottom = 10.dp))
}

@Composable
private fun Cover(url: Any?, size: androidx.compose.ui.unit.Dp, round: Boolean = false) {
    AsyncImage(
        model = url, contentDescription = null, contentScale = ContentScale.Crop,
        modifier = Modifier.size(size).clip(if (round) CircleShape else RoundedCornerShape(6.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant),
    )
}

@Composable
fun TrackRow(t: Track, playing: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Cover(t.coverUrl, 48.dp)
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            Text(t.title, maxLines = 1, overflow = TextOverflow.Ellipsis,
                color = if (playing) Accent else Color.White, fontWeight = FontWeight.Medium)
            Text(t.artist, maxLines = 1, overflow = TextOverflow.Ellipsis, color = Muted, fontSize = 13.sp)
        }
        if (t.duration > 0) Text(formatTime(t.duration * 1000L), color = Muted, fontSize = 12.sp)
    }
}

@Composable
private fun CollectionCard(c: Collection, onClick: () -> Unit) {
    Column(Modifier.width(148.dp).clickable(onClick = onClick)) {
        Cover(c.coverUrl, 148.dp, round = c.kind == CollectionKind.ARTIST)
        Text(c.title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(top = 8.dp))
        Text(c.subtitle, maxLines = 2, overflow = TextOverflow.Ellipsis, color = Muted, fontSize = 12.sp)
    }
}

@Composable
private fun CollectionRow(items: List<Collection>, onOpen: (Collection) -> Unit) {
    LazyRow(contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        items(items, key = { it.kind.name + it.id }) { CollectionCard(it) { onOpen(it) } }
    }
}

fun formatTime(ms: Long): String {
    val s = (ms / 1000).coerceAtLeast(0)
    return "%d:%02d".format(s / 60, s % 60)
}

// ---- Home ---------------------------------------------------------------------

@Composable
fun HomeScreen(player: PlayerConnection, onOpen: (Collection) -> Unit) {
    val np by player.state.collectAsState()
    Loader(Unit, { Api.home() }) { h: Home ->
        LazyColumn(Modifier.fillMaxSize()) {
            item {
                Text("Home", fontSize = 30.sp, fontWeight = FontWeight.Black,
                    modifier = Modifier.statusBarsPadding().padding(horizontal = 16.dp, vertical = 12.dp))
            }
            if (h.mixedForYou.isNotEmpty()) {
                item { SectionTitle("Mixed for you") }
                item { CollectionRow(h.mixedForYou, onOpen) }
            }
            if (h.quickPicks.isNotEmpty()) {
                item { SectionTitle("Quick picks") }
                itemsIndexed(h.quickPicks.take(8)) { i, t ->
                    TrackRow(t, np.trackId == t.id) { player.play("quick", h.quickPicks, i) }
                }
            }
            if (h.madeForYou.isNotEmpty()) {
                item { SectionTitle("Made for you") }
                item { CollectionRow(h.madeForYou, onOpen) }
            }
            if (h.recent.isNotEmpty()) {
                item { SectionTitle("Recently played") }
                itemsIndexed(h.recent.take(6)) { i, t ->
                    TrackRow(t, np.trackId == t.id) { player.play("recent", h.recent, i) }
                }
            }
            if (h.albums.isNotEmpty()) {
                item { SectionTitle("Popular albums") }
                item { CollectionRow(h.albums, onOpen) }
            }
            if (h.trending.isNotEmpty()) {
                item { SectionTitle("Trending") }
                itemsIndexed(h.trending.take(10)) { i, t ->
                    TrackRow(t, np.trackId == t.id) { player.play("trending", h.trending, i) }
                }
            }
            if (h.artists.isNotEmpty()) {
                item { SectionTitle("Artists") }
                item { CollectionRow(h.artists, onOpen) }
            }
            item { Spacer(Modifier.height(24.dp)) }
        }
    }
}

// ---- Search -------------------------------------------------------------------

@Composable
fun SearchScreen(player: PlayerConnection, onOpen: (Collection) -> Unit) {
    val np by player.state.collectAsState()
    var query by rememberSaveable { mutableStateOf("") }
    var results by remember { mutableStateOf<SearchResults?>(null) }
    var loading by remember { mutableStateOf(false) }

    LaunchedEffect(query) {
        val q = query.trim()
        if (q.length < 2) { results = null; return@LaunchedEffect }
        delay(350) // debounce typing
        loading = true
        results = runCatching { Api.search(q) }.getOrNull()
        loading = false
    }

    LazyColumn(Modifier.fillMaxSize()) {
        item {
            OutlinedTextField(query, { query = it }, placeholder = { Text("Songs, artists, albums") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().statusBarsPadding().padding(16.dp))
        }
        if (loading && results == null) item {
            Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        }
        val r = results
        if (r != null) {
            val key = Catalog.searchKey(query.trim())
            if (r.tracks.isNotEmpty()) {
                item { SectionTitle("Songs") }
                itemsIndexed(r.tracks) { i, t -> TrackRow(t, np.trackId == t.id) { player.play(key, r.tracks, i) } }
            }
            if (r.artists.isNotEmpty()) {
                item { SectionTitle("Artists") }
                item { CollectionRow(r.artists, onOpen) }
            }
            if (r.albums.isNotEmpty()) {
                item { SectionTitle("Albums") }
                item { CollectionRow(r.albums, onOpen) }
            }
            if (r.tracks.isEmpty() && r.albums.isEmpty() && r.artists.isEmpty()) item {
                Text("No results", color = Muted, modifier = Modifier.padding(16.dp))
            }
        }
    }
}

// ---- Library ------------------------------------------------------------------

@Composable
fun LibraryScreen(player: PlayerConnection, onOpen: (Collection) -> Unit, onSignOut: () -> Unit) {
    val np by player.state.collectAsState()
    Loader(Unit, { Api.library() }) { l: Library ->
        LazyColumn(Modifier.fillMaxSize()) {
            item {
                Row(Modifier.fillMaxWidth().statusBarsPadding().padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text("Your Library", fontSize = 30.sp, fontWeight = FontWeight.Black, modifier = Modifier.weight(1f))
                    TextButton(onClick = onSignOut) { Text("Sign out", color = Muted) }
                }
            }
            if (l.playlists.isNotEmpty()) {
                item { SectionTitle("Playlists") }
                item { CollectionRow(l.playlists, onOpen) }
            }
            if (l.albums.isNotEmpty()) {
                item { SectionTitle("Albums") }
                item { CollectionRow(l.albums, onOpen) }
            }
            if (l.artists.isNotEmpty()) {
                item { SectionTitle("Artists") }
                item { CollectionRow(l.artists, onOpen) }
            }
            item {
                Row(Modifier.fillMaxWidth().padding(end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) { SectionTitle("Liked songs") }
                    if (l.liked.isNotEmpty()) {
                        IconButton(onClick = { player.play("liked", l.liked, 0, shuffle = true) }) {
                            Icon(Icons.Filled.Shuffle, "Shuffle liked songs", tint = Accent)
                        }
                    }
                }
            }
            if (l.liked.isEmpty()) item { Text("Songs you like appear here.", color = Muted, modifier = Modifier.padding(horizontal = 16.dp)) }
            itemsIndexed(l.liked) { i, t -> TrackRow(t, np.trackId == t.id) { player.play("liked", l.liked, i) } }
            item { Spacer(Modifier.height(24.dp)) }
        }
    }
}

// ---- Playlist / album / artist -------------------------------------------------------

@Composable
fun CollectionScreen(c: Collection, player: PlayerConnection, onOpen: (Collection) -> Unit, onBack: () -> Unit) {
    val np by player.state.collectAsState()
    val key = Catalog.collectionKey(c)
    Loader(key, { Api.collection(c.kind, c.id) }) { list: TrackList ->
        LazyColumn(Modifier.fillMaxSize()) {
            item {
                Column(Modifier.fillMaxWidth().statusBarsPadding()) {
                    IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                        Cover(list.coverUrl.ifEmpty { c.coverUrl }, 220.dp, round = c.kind == CollectionKind.ARTIST)
                    }
                    Text(list.title.ifEmpty { c.title }, fontSize = 26.sp, fontWeight = FontWeight.Black,
                        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 18.dp))
                    Text(list.subtitle.ifEmpty { c.subtitle }, color = Muted, modifier = Modifier.padding(horizontal = 16.dp))
                    Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Button(onClick = { player.play(key, list.tracks, 0) }, enabled = list.tracks.isNotEmpty()) {
                            Icon(Icons.Filled.PlayArrow, null); Text("Play")
                        }
                        OutlinedButton(onClick = { player.play(key, list.tracks, 0, shuffle = true) }, enabled = list.tracks.isNotEmpty()) {
                            Icon(Icons.Filled.Shuffle, null, tint = Accent); Text(" Shuffle", color = Color.White)
                        }
                    }
                }
            }
            itemsIndexed(list.tracks) { i, t -> TrackRow(t, np.trackId == t.id) { player.play(key, list.tracks, i) } }
            item { Spacer(Modifier.height(24.dp)) }
        }
    }
}

// ---- Player -------------------------------------------------------------------

@Composable
fun MiniPlayer(np: NowPlaying, player: PlayerConnection, onOpen: () -> Unit) {
    Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant).clickable(onClick = onOpen)) {
        Row(Modifier.padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Cover(np.artworkUri, 42.dp)
            Column(Modifier.weight(1f).padding(horizontal = 10.dp)) {
                Text(np.title, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.SemiBold)
                Text(np.artist, maxLines = 1, overflow = TextOverflow.Ellipsis, color = Muted, fontSize = 12.sp)
            }
            IconButton(onClick = player::toggle) {
                Icon(if (np.isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow, if (np.isPlaying) "Pause" else "Play")
            }
            IconButton(onClick = player::next, enabled = np.hasNext) { Icon(Icons.Filled.SkipNext, "Next") }
        }
        if (np.durationMs > 0) {
            Box(Modifier.fillMaxWidth().height(2.dp).background(Color(0x33FFFFFF))) {
                Box(Modifier.fillMaxWidth((np.positionMs.toFloat() / np.durationMs).coerceIn(0f, 1f)).height(2.dp).background(Accent))
            }
        }
    }
}

@Composable
fun NowPlayingScreen(np: NowPlaying, player: PlayerConnection, onClose: () -> Unit) {
    val scope = rememberCoroutineScope()
    var starred by remember(np.trackId) { mutableStateOf(np.trackId?.let { Catalog.cachedTrack(it)?.isStarred } ?: false) }
    var dragging by remember { mutableStateOf<Float?>(null) }

    Column(
        Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(Color(0xFF1C2A22), MaterialTheme.colorScheme.background)))
            .statusBarsPadding().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.fillMaxWidth()) {
            IconButton(onClick = onClose) { Icon(Icons.Filled.KeyboardArrowDown, "Close") }
        }
        Spacer(Modifier.height(16.dp))
        AsyncImage(model = np.artworkUri, contentDescription = null, contentScale = ContentScale.Crop,
            modifier = Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(10.dp))
                .background(MaterialTheme.colorScheme.surfaceVariant))
        Spacer(Modifier.height(28.dp))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(np.title, fontSize = 22.sp, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(np.artist, color = Muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            IconButton(onClick = {
                val id = np.trackId ?: return@IconButton
                starred = !starred
                val want = starred
                scope.launch { runCatching { Api.setStarred(id, want) }.onFailure { starred = !want } }
            }) {
                Icon(if (starred) Icons.Filled.Favorite else Icons.Filled.FavoriteBorder,
                    if (starred) "Unlike" else "Like", tint = if (starred) Accent else Color.White)
            }
        }
        val dur = np.durationMs.coerceAtLeast(1)
        Slider(
            value = dragging ?: (np.positionMs.toFloat() / dur).coerceIn(0f, 1f),
            onValueChange = { dragging = it },
            onValueChangeFinished = { dragging?.let { player.seekTo((it * dur).toLong()) }; dragging = null },
            colors = SliderDefaults.colors(thumbColor = Color.White, activeTrackColor = Accent),
        )
        Row(Modifier.fillMaxWidth()) {
            Text(formatTime(dragging?.let { (it * dur).toLong() } ?: np.positionMs), color = Muted, fontSize = 12.sp)
            Spacer(Modifier.weight(1f))
            Text(formatTime(np.durationMs), color = Muted, fontSize = 12.sp)
        }
        Spacer(Modifier.height(12.dp))
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(24.dp)) {
            IconButton(onClick = player::previous, modifier = Modifier.size(56.dp)) {
                Icon(Icons.Filled.SkipPrevious, "Previous", Modifier.size(36.dp))
            }
            FilledIconButton(onClick = player::toggle, modifier = Modifier.size(72.dp),
                colors = IconButtonDefaults.filledIconButtonColors(containerColor = Color.White, contentColor = Color.Black)) {
                Icon(if (np.isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                    if (np.isPlaying) "Pause" else "Play", Modifier.size(40.dp))
            }
            IconButton(onClick = player::next, enabled = np.hasNext, modifier = Modifier.size(56.dp)) {
                Icon(Icons.Filled.SkipNext, "Next", Modifier.size(36.dp))
            }
        }
    }
}
