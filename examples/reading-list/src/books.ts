// The books of the app: the database that keeps them, and the search in the
// public catalog of Open Library.
import { createQuery, createQueryRow, Database } from "@solidrt/core/data"

export type Book = { key: string; title: string; author: string }

let db = await Database.open("books.db", "rw+")
await db.exec(`
  create table if not exists books (
    key text primary key,
    title text not null,
    author text not null,
    read integer not null default 0
  )
`)

export function createBooks() {
  return createQuery(db, "select key, title, author, read from books order by title")
}

export function createBook(key: () => string) {
  return createQueryRow(db, "select key, title, author, read from books where key = ?", () => [key()])
}

export function addBook(book: Book) {
  return db.run("insert or ignore into books (key, title, author) values (?, ?, ?)", [
    book.key,
    book.title,
    book.author,
  ])
}

export function setRead(key: string, read: boolean) {
  return db.run("update books set read = ? where key = ?", [read, key])
}

export function removeBook(key: string) {
  return db.run("delete from books where key = ?", [key])
}

// A test gives a different address.
export let catalog = { url: "https://openlibrary.org" }

const MAX_RESULTS = 20

type SearchAnswer = { docs: { key: string; title: string; author_name?: string[] }[] }

export async function searchBooks(text: string): Promise<Book[]> {
  let params = new URLSearchParams({
    q: text,
    limit: String(MAX_RESULTS),
    fields: "key,title,author_name",
  })
  let response = await fetch(`${catalog.url}/search.json?${params}`)
  if (!response.ok) throw new Error(`The catalog gave status ${response.status}`)
  let answer: SearchAnswer = await response.json()
  return answer.docs.map((doc) => ({
    // "/works/OL893414W" becomes "OL893414W".
    key: doc.key.slice(doc.key.lastIndexOf("/") + 1),
    title: doc.title,
    author: doc.author_name?.[0] ?? "Unknown author",
  }))
}
