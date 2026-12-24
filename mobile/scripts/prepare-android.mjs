import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const mobile = join(dirname(fileURLToPath(import.meta.url)), '..');
const { identifier } = JSON.parse(
  readFileSync(join(mobile, 'src-tauri', 'tauri.conf.json'), 'utf8'),
);
const app = join(mobile, 'src-tauri', 'gen', 'android', 'app');
const main = join(app, 'src', 'main');

function change(file, from, to) {
  const text = readFileSync(file, 'utf8');
  if (text.split(from).length !== 2)
    throw new Error(`The Android template changed: "${from}" isn't in ${file} exactly once.`);
  writeFileSync(
    file,
    text.replace(from, () => to),
  );
}

const manifest = join(main, 'AndroidManifest.xml');
change(
  manifest,
  '<uses-permission android:name="android.permission.INTERNET" />',
  `<uses-permission android:name="android.permission.INTERNET" />
    <uses-permission android:name="android.permission.ACCESS_NETWORK_STATE" />`,
);
change(
  manifest,
  '    <application\n',
  `    <application
        android:allowBackup="false"
        android:dataExtractionRules="@xml/no_backup"
        android:networkSecurityConfig="@xml/network_security"
`,
);
const gradle = join(app, 'build.gradle.kts');
change(gradle, 'targetSdk = 37', 'targetSdk = 36');
change(
  gradle,
  `            optimization {
               enable = true
            }`,
  `            optimization {
               enable = false
            }`,
);
change(
  gradle,
  '\ndependencies {\n',
  '\ndependencies {\n    implementation("com.google.mlkit:barcode-scanning:17.3.0")\n',
);

const xml = join(main, 'res', 'xml');
mkdirSync(xml, { recursive: true });
writeFileSync(
  join(xml, 'network_security.xml'),
  `<?xml version="1.0" encoding="utf-8"?>
<network-security-config>
    <base-config cleartextTrafficPermitted="false" />
    <domain-config cleartextTrafficPermitted="true">
        <domain includeSubdomains="false">127.0.0.1</domain>
    </domain-config>
</network-security-config>
`,
);
writeFileSync(
  join(xml, 'no_backup.xml'),
  `<?xml version="1.0" encoding="utf-8"?>
<data-extraction-rules>
    <cloud-backup>
        <exclude domain="root" />
    </cloud-backup>
    <device-transfer>
        <exclude domain="root" />
    </device-transfer>
</data-extraction-rules>
`,
);

const icon = (ring, dot) => `<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp"
    android:height="108dp"
    android:viewportWidth="108"
    android:viewportHeight="108">
    <path
        android:pathData="M54,35.8a18.2,18.2 0,1 1,0 36.4a18.2,18.2 0,1 1,0 -36.4z"
        android:strokeWidth="7.2"
        android:strokeColor="${ring}" />
    <path
        android:pathData="M70.4,28.6a7.4,7.4 0,1 1,0 14.8a7.4,7.4 0,1 1,0 -14.8z"
        android:fillColor="${dot}" />
</vector>
`;
const drawable = join(main, 'res', 'drawable');
const adaptive = join(main, 'res', 'mipmap-anydpi-v26');
for (const folder of [drawable, adaptive]) mkdirSync(folder, { recursive: true });
writeFileSync(join(drawable, 'nod_icon.xml'), icon('#FF91AC', '#FAFAFA'));
writeFileSync(join(drawable, 'nod_icon_single_colour.xml'), icon('#FFFFFF', '#FFFFFF'));
writeFileSync(
  join(drawable, 'nod_icon_tile.xml'),
  `<?xml version="1.0" encoding="utf-8"?>
<shape xmlns:android="http://schemas.android.com/apk/res/android">
    <solid android:color="#242424" />
</shape>
`,
);
for (const name of ['ic_launcher', 'ic_launcher_round'])
  writeFileSync(
    join(adaptive, `${name}.xml`),
    `<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/nod_icon_tile" />
    <foreground android:drawable="@drawable/nod_icon" />
    <monochrome android:drawable="@drawable/nod_icon_single_colour" />
</adaptive-icon>
`,
  );

writeFileSync(
  join(main, 'java', ...identifier.split('.'), 'MainActivity.kt'),
  `package ${identifier}

import android.graphics.Color
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.View
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.core.graphics.ColorUtils
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat

private const val PAGE_COLOR = "getComputedStyle(document.documentElement).backgroundColor"

class MainActivity : TauriActivity() {
  private val clock = Handler(Looper.getMainLooper())
  private var page: WebView? = null
  private var shown: Int? = null
  private val follow = object : Runnable {
    override fun run() {
      page?.evaluateJavascript(PAGE_COLOR) { paintBars(it) }
      clock.postDelayed(this, 1000)
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    ViewCompat.setOnApplyWindowInsetsListener(findViewById<View>(android.R.id.content)) { view, insets ->
      val taken = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime(),
      )
      view.setPadding(taken.left, taken.top, taken.right, taken.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    page = webView
  }

  override fun onResume() {
    super.onResume()
    clock.post(follow)
  }

  override fun onPause() {
    clock.removeCallbacks(follow)
    CookieManager.getInstance().flush()
    super.onPause()
  }

  private fun paintBars(value: String?) {
    val parts = Regex("[0-9.]+").findAll(value ?: return).map { it.value }.toList()
    if (parts.size != 3) return
    val (red, green, blue) = parts.map { it.toFloat().toInt().coerceIn(0, 255) }
    val color = Color.rgb(red, green, blue)
    if (color == shown) return
    shown = color
    val light = ColorUtils.calculateLuminance(color) > 0.5
    findViewById<View>(android.R.id.content).setBackgroundColor(color)
    WindowCompat.getInsetsController(window, window.decorView).apply {
      isAppearanceLightStatusBars = light
      isAppearanceLightNavigationBars = light
    }
  }
}
`,
);
