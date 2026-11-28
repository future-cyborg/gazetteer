%% Erlang sample fixture
-module(sample).
-export([greet/1, add/2]).

greet(Name) ->
    io:format("Hello, ~s~n", [Name]).

add(A, B) ->
    A + B.
