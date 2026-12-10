# Live development preview

Run `npm run dev` from `app`, then open `http://localhost:1420/preview.html`.
The preview fills the browser with the actual application and opens secondary
windows over it. Downloads and settings use the existing shared in-memory demo
backend, so changes in a secondary window also appear in the main window.
Drag a window by its title bar and close it with its Close button or Escape.

The default is dark Liquid Glass with a download selected. Existing review
parameters are passed to the main app, for example
`?theme=light&sheet=settings:appearance`. Use `?open=addurl` or
`?open=progress/demo0` to open a download window after the app starts.

In the expanded download window, **Speed Details** sits between **Fewer
details** and **Limit**. Its right arrow opens the existing speed graph and
Now/Average/Peak statistics; its left arrow hides them again. **More details**
hides both the graph and the Speed Details control. The Speed Details preference
is remembered for the progress window, and the right-click menu no longer has a
separate Details action.
Vite updates the app when its source files change. This host is a development
entry point and does not change the native application or production build.
