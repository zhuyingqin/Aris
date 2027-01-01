// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import JournalAdvisor from "./JournalAdvisor";

afterEach(cleanup);
it("sends a single explicit billed request, with no export, background calls or storage", async () => {
  const search = vi.fn().mockResolvedValue({results:[{title:"Test Journal",issn:"1234-5678",topics:[]}], more:false, edition:"2026"});
  const { container } = render(<JournalAdvisor language="cn" search={search} />);
  fireEvent.change(screen.getByRole("searchbox"), {target: {value:"Fuzzy"}});
  fireEvent.change(screen.getAllByRole("spinbutton")[0], {target: {value:"50"}});
  expect(search).not.toHaveBeenCalled();
  const button = screen.getByRole("button", {name:/查询 · 1 积分/});
  fireEvent.click(button); fireEvent.click(button);
  expect(await screen.findByText("Test Journal")).toBeTruthy();
  expect(search).toHaveBeenCalledTimes(1);
  expect(search).toHaveBeenCalledWith({query:"Fuzzy",publisher:"",oa:false,maxFirstDays:50,maxReviewDays:undefined});
  expect(container.querySelector("[download],iframe")).toBeNull();
  expect(localStorage.length).toBe(0);
});

it("does not repeat a refused search and points nonmembers to the required tiers", async () => {
  const search = vi.fn().mockRejectedValue("membership");
  render(<JournalAdvisor language="en" search={search} />);
  fireEvent.change(screen.getByRole("searchbox"), {target:{value:"TNNLS"}});
  fireEvent.click(screen.getByRole("button"));
  expect((await screen.findByRole("alert")).textContent).toContain("Go, Plus or Pro");
  expect(search).toHaveBeenCalledTimes(1);
});
