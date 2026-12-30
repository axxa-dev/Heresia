package ro.heresia;

import android.content.Context;
import android.content.SharedPreferences;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;
import android.util.Base64;
import android.util.Log;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.security.KeyStore;
import javax.crypto.AEADBadTagException;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/**
 * What the person gives an extension in confidence. The file holds it only sealed, with a key that Android keeps and gives
 * to nobody, not even to this application; what is sealed for one name does not open under another.
 */
final class Secrets {
    private static final String KEY = "heresia-secrets", FORM = "AES/GCM/NoPadding";
    private static final int NONCE = 12, TAG = 128;

    private Secrets() {}

    /** The one of this name; null where there is none, or none that opens. */
    static synchronized String read(Context context, String name) {
        String kept = file(context).getString(name, null);
        if (kept == null) return null;
        try {
            byte[] sealed = Base64.decode(kept, Base64.NO_WRAP);
            if (sealed.length <= NONCE) return null;
            Cipher cipher = Cipher.getInstance(FORM);
            cipher.init(Cipher.DECRYPT_MODE, key(), new GCMParameterSpec(TAG, sealed, 0, NONCE));
            cipher.updateAAD(name.getBytes(StandardCharsets.UTF_8));
            return new String(cipher.doFinal(sealed, NONCE, sealed.length - NONCE), StandardCharsets.UTF_8);
        } catch (GeneralSecurityException | IOException | IllegalArgumentException closed) {
            failed(closed);
            return null;
        }
    }

    /** Keeps `value` under this name, or forgets what is there when it is empty; whether it is so now. */
    static synchronized boolean write(Context context, String name, String value) {
        SharedPreferences.Editor file = file(context).edit();
        if (value.isEmpty()) return file.remove(name).commit();
        try {
            Cipher cipher = Cipher.getInstance(FORM);
            // Android gives it a number of its own, never the same twice.
            cipher.init(Cipher.ENCRYPT_MODE, key());
            cipher.updateAAD(name.getBytes(StandardCharsets.UTF_8));
            byte[] nonce = cipher.getIV();
            byte[] closed = cipher.doFinal(value.getBytes(StandardCharsets.UTF_8));
            if (nonce.length != NONCE) return false;
            byte[] sealed = new byte[NONCE + closed.length];
            System.arraycopy(nonce, 0, sealed, 0, NONCE);
            System.arraycopy(closed, 0, sealed, NONCE, closed.length);
            return file.putString(name, Base64.encodeToString(sealed, Base64.NO_WRAP)).commit();
        } catch (GeneralSecurityException | IOException refused) {
            failed(refused);
            return false;
        }
    }

    private static SharedPreferences file(Context context) {
        return context.getSharedPreferences("secrets", Context.MODE_PRIVATE);
    }

    private static SecretKey key() throws GeneralSecurityException, IOException {
        KeyStore store = KeyStore.getInstance("AndroidKeyStore");
        store.load(null);
        if (store.getKey(KEY, null) instanceof SecretKey there) return there;
        KeyGenerator maker = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        maker.init(new KeyGenParameterSpec.Builder(KEY, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        return maker.generateKey();
    }

    /** Neither the name nor what the system says of it is written down, only what kind of failure it was. */
    private static void failed(Exception why) {
        Log.w("Heresia", why instanceof AEADBadTagException
                ? "a secret does not open with the key that is here" : "the key store refused: " + why.getClass().getSimpleName());
    }
}
