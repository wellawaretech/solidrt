import { render } from "@solidrt/core"
import { theme, Window } from "@solidrt/components"
import { Route, Router } from "@solidrt/router"
import { App } from "./app"
import { Add } from "./routes/add"
import { BookDetails } from "./routes/book"
import { Home } from "./routes/home"
import { NotFound } from "./routes/not-found"

render(() => (
  <Window title="Reading List" style={{ backgroundColor: theme.color.background }}>
    <Router initial="/">
      <Route path="/" component={App}>
        <Route path="/" component={Home} />
        <Route path="/add" component={Add} />
        <Route path="/book/$key" component={BookDetails} />
        <Route path="/$" component={NotFound} />
      </Route>
    </Router>
  </Window>
))
