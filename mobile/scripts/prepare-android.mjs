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
  `
configurations.all {
    resolutionStrategy.dependencySubstitution {
        substitute(module("com.google.android.gms:play-services-mlkit-barcode-scanning"))
            .using(module("com.google.mlkit:barcode-scanning:17.3.0"))
    }
}

dependencies {
`,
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

writeFileSync(
  join(main, 'java', ...identifier.split('.'), 'MainActivity.kt'),
  `package ${identifier}

import android.content.res.Configuration
import android.graphics.Color
import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
    val content = findViewById<View>(android.R.id.content)
    content.setBackgroundColor(
      Color.parseColor(if (night == Configuration.UI_MODE_NIGHT_YES) "#191919" else "#fdfdfd"),
    )
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val taken = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or
          WindowInsetsCompat.Type.displayCutout() or
          WindowInsetsCompat.Type.ime(),
      )
      view.setPadding(taken.left, taken.top, taken.right, taken.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }
}
`,
);
