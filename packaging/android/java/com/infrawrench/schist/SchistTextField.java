package com.infrawrench.schist;

import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.text.Editable;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.PopupWindow;

/**
 * A native editor over the active field. NativeActivity takes ownership of
 * the main surface, so Android needs a separate window to draw its views.
 * The window occupies just the visible part of the text inside the field.
 */
final class SchistTextField {
    final long id;
    private final View anchor;
    private final EditText editor;
    private final PopupWindow window;
    private long revision;
    private boolean updating;
    private boolean closing;

    SchistTextField(SchistActivity activity, long id, String label, String hint, int[] layout) {
        this.id = id;
        anchor = activity.getWindow().getDecorView();
        FrameLayout clip = new FrameLayout(activity);
        editor = new EditText(activity);
        clip.addView(editor);
        int flags = layout[11];
        boolean multiline = (flags & 1) != 0;
        boolean submit = !multiline || (flags & 2) != 0;
        boolean search = (flags & 4) != 0;
        boolean number = (flags & 8) != 0;
        editor.setSingleLine(!multiline);
        editor.setInputType(number
            ? InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_SIGNED
                | InputType.TYPE_NUMBER_FLAG_DECIMAL
            : InputType.TYPE_CLASS_TEXT | (multiline ? InputType.TYPE_TEXT_FLAG_MULTI_LINE : 0));
        editor.setImeOptions(EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN
            | (search ? EditorInfo.IME_ACTION_SEARCH
                : submit ? EditorInfo.IME_ACTION_DONE : EditorInfo.IME_ACTION_NONE));
        editor.setGravity((number ? Gravity.END : Gravity.START)
            | (multiline ? Gravity.TOP : Gravity.CENTER_VERTICAL));
        editor.setBackground(null);
        editor.setIncludeFontPadding(false);
        editor.setMinWidth(0);
        editor.setMinHeight(0);
        editor.setPadding(0, 0, 0, 0);
        editor.setHint(hint);
        if (!label.isEmpty()) editor.setContentDescription(label);
        editor.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {}
            @Override public void afterTextChanged(Editable s) {
                if (updating || closing) return;
                SchistActivity.textFieldEvent(id, ++revision, s.toString(),
                    editor.getSelectionStart(), editor.getSelectionEnd(), 0, false);
            }
        });
        editor.setOnEditorActionListener((v, action, event) -> {
            if (!submit || event != null || action == EditorInfo.IME_ACTION_NONE) return false;
            key(KeyEvent.KEYCODE_ENTER, false);
            return true;
        });
        editor.setOnKeyListener((v, code, event) -> {
            if (composing()) return false;
            boolean shift = event.isShiftPressed();
            if (code == KeyEvent.KEYCODE_NUMPAD_ENTER) code = KeyEvent.KEYCODE_ENTER;
            if (code == KeyEvent.KEYCODE_TAB || code == KeyEvent.KEYCODE_ESCAPE
                || (code == KeyEvent.KEYCODE_ENTER && submit && !(multiline && shift))
                || (search && (code == KeyEvent.KEYCODE_DPAD_UP || code == KeyEvent.KEYCODE_DPAD_DOWN))) {
                if (event.getAction() == KeyEvent.ACTION_DOWN) key(code, shift);
                return true;
            }
            return false;
        });

        window = new PopupWindow(clip, 1, 1, true);
        window.setBackgroundDrawable(new ColorDrawable(Color.TRANSPARENT));
        window.setElevation(0);
        window.setAnimationStyle(0);
        window.setTouchModal(false);
        window.setIsLaidOutInScreen(true);
        window.setInputMethodMode(PopupWindow.INPUT_METHOD_NEEDED);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE);
        window.setOnDismissListener(() -> {
            if (!closing) key(KeyEvent.KEYCODE_ESCAPE, false);
        });
    }

    private void key(int code, boolean shift) {
        SchistActivity.textFieldEvent(id, revision, "", 0, 0, code, shift);
    }

    private boolean composing() {
        return BaseInputConnection.getComposingSpanStart(editor.getText()) >= 0;
    }

    void update(long version, String text, int start, int end, boolean reset, int[] layout) {
        // Keep applying geometry during composition, but never roll a more
        // recent keystroke back while Rust is processing the previous one.
        if (version == revision && !composing()) {
            updating = true;
            try {
                boolean replace = !text.contentEquals(editor.getText());
                if (replace) editor.setText(text);
                if (replace || reset) {
                    int length = editor.length();
                    editor.setSelection(Math.min(start, length), Math.min(end, length));
                }
            } finally {
                updating = false;
            }
        }
        // Full bounds, visible bounds, font size, colors and flags are sent
        // in physical pixels by native_input/android.rs.
        int x = layout[4], y = layout[5], width = layout[6], height = layout[7];
        if (width <= 0 || height <= 0) {
            close();
            return;
        }
        closing = false;
        editor.setTextSize(TypedValue.COMPLEX_UNIT_PX, layout[8]);
        editor.setTextColor(0xff000000 | layout[9]);
        editor.setHintTextColor(0xff000000 | layout[10]);
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(layout[2], layout[3]);
        params.gravity = Gravity.TOP | Gravity.LEFT;
        params.leftMargin = layout[0] - x;
        params.topMargin = layout[1] - y;
        editor.setLayoutParams(params);
        int[] origin = new int[2];
        anchor.getLocationOnScreen(origin);
        x += origin[0];
        y += origin[1];
        if (window.isShowing()) {
            window.update(x, y, width, height);
        } else if (anchor.isAttachedToWindow()) {
            window.setWidth(width);
            window.setHeight(height);
            window.showAtLocation(anchor, Gravity.LEFT | Gravity.TOP, x, y);
            editor.requestFocus();
            editor.post(() -> {
                if (editor.isAttachedToWindow() && editor.hasFocus()) {
                    editor.getContext().getSystemService(InputMethodManager.class)
                        .showSoftInput(editor, InputMethodManager.SHOW_IMPLICIT);
                }
            });
        }
    }

    void close() {
        closing = true;
        window.dismiss();
    }
}
